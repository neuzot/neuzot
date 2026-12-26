//! One request per connection. Dropping a connection cancels the request.
pub mod desktop;
#[cfg(feature = "ocr")]
mod ocr;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{future::Future, io, num::NonZeroU64, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    time::timeout,
};

#[derive(Copy, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Unit {
    Selection,
    Word,
    Sentence,
    Paragraph,
}

/// A bare unit is the original keyboard protocol. A pinned request must never
/// degrade to that protocol, even if the supplied window ID is malformed.
#[derive(Copy, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Request {
    Legacy(#[serde(deserialize_with = "string_unit")] Unit),
    Window {
        #[serde(deserialize_with = "string_unit")]
        unit: Unit,
        expected_window_id: NonZeroU64,
    },
}

// Serde can also decode unit variants from maps. Only strings identify units here.
fn string_unit<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Unit, D::Error> {
    let name = String::deserialize(input)?;
    Unit::deserialize(serde::de::value::StrDeserializer::new(&name))
}

impl Request {
    pub fn unit(self) -> Unit {
        match self {
            Self::Legacy(unit) | Self::Window { unit, .. } => unit,
        }
    }
}

#[derive(Copy, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Pty,
    Primary,
    Atspi,
    Browser,
    Ocr,
}
#[derive(Copy, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Failure {
    NoTarget,
    Unsupported,
    Forbidden,
    Timeout,
    Extraction,
    Stale,
    Cancelled,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Identity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub app_id: String,
    pub window_id: String,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Selection {
        owner: String,
        serial: u64,
    },
    Pointer {
        global: Point,
        local: Point,
        scale: f64,
    },
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Snapshot {
    pub identity: Identity,
    pub target: Target,
    pub sensitive: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Excerpt {
    pub before: String,
    pub after: String,
}
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Metadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Excerpt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Rect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Content {
    pub text: String,
    pub source: Source,
    #[serde(default)]
    pub metadata: Metadata,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Extract {
    pub unit: Unit,
    pub identity: Identity,
    pub content: Content,
}

pub type Outcome<T> = Result<T, Failure>;
pub type Reply = Outcome<Extract>;
pub trait Provider: Send + Sync + 'static {
    fn snapshot(&self, request: Request) -> impl Future<Output = Outcome<Snapshot>> + Send;
    fn read(
        &self,
        request: Request,
        target: &Snapshot,
    ) -> impl Future<Output = Outcome<Content>> + Send;
}
impl Rect {
    pub fn contains(&self, p: &Point) -> bool {
        p.x >= self.x && p.x < self.x + self.width && p.y >= self.y && p.y < self.y + self.height
    }
}
async fn route(provider: &impl Provider, request: Request) -> Reply {
    let unit = request.unit();
    if matches!(request, Request::Window { .. }) && !matches!(unit, Unit::Selection | Unit::Word) {
        return Err(Failure::Unsupported);
    }
    let before = provider.snapshot(request).await?;
    if before.sensitive {
        return Err(Failure::Forbidden);
    }
    if let Request::Window {
        expected_window_id, ..
    } = request
    {
        let id = &before.identity.window_id;
        if *id != expected_window_id.to_string()
            || matches!(&before.target, Target::Selection { owner, .. } if owner != id)
        {
            return Err(Failure::Stale);
        }
    }
    match &before.target {
        Target::Selection { owner, .. } if unit == Unit::Selection && !owner.is_empty() => {}
        Target::Pointer { scale, .. } if unit != Unit::Selection && *scale > 0. => {}
        _ => return Err(Failure::Extraction),
    }
    let content = provider.read(request, &before).await?;
    if matches!(request, Request::Window { .. })
        && !matches!(content.source, Source::Atspi | Source::Browser)
    {
        return Err(Failure::Unsupported);
    }
    if content.text.trim().is_empty() {
        return Err(Failure::NoTarget);
    }
    if unit != Unit::Word && content.source == Source::Ocr {
        return Err(Failure::Forbidden);
    }
    if let Target::Pointer { global, .. } = &before.target {
        if matches!(content.source, Source::Primary | Source::Pty) {
            return Err(Failure::Unsupported);
        }
        if !content
            .metadata
            .bounds
            .as_ref()
            .is_some_and(|r| r.contains(global))
        {
            return Err(Failure::NoTarget);
        }
    }
    let after = provider.snapshot(request).await?;
    if after.sensitive {
        return Err(Failure::Forbidden);
    }
    if before != after {
        return Err(Failure::Stale);
    }
    Ok(Extract {
        unit,
        identity: before.identity,
        content,
    })
}
const LIMIT: usize = 1024 * 1024;
pub async fn receive<T: DeserializeOwned>(s: &mut UnixStream, limit: usize) -> io::Result<T> {
    let size = s.read_u32().await? as usize;
    if size == 0 || size > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; size];
    s.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}
pub async fn send(s: &mut UnixStream, value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| io::ErrorKind::InvalidData)?;
    if bytes.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    s.write_u32(bytes.len() as u32).await?;
    s.write_all(&bytes).await
}
async fn connection(mut s: UnixStream, p: &impl Provider, budget: Duration) -> io::Result<()> {
    let Ok(Ok(request)) = timeout(Duration::from_secs(1), receive::<Request>(&mut s, 128)).await
    else {
        return Ok(());
    };
    let reply = tokio::select! {
        biased;
        _=s.read_u8()=>return Ok(()),
        result=timeout(budget,route(p,request))=>result.unwrap_or(Err(Failure::Timeout))
    };
    timeout(Duration::from_secs(1), send(&mut s, &reply)).await??;
    Ok(())
}
pub async fn serve(listener: UnixListener, p: impl Provider, budget: Duration) -> io::Result<()> {
    let p = Arc::new(p);
    let slots = Arc::new(tokio::sync::Semaphore::new(32));
    loop {
        let permit = slots.clone().acquire_owned().await.unwrap();
        let (s, _) = listener.accept().await?;
        let p = p.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = connection(s, p.as_ref(), budget).await;
        });
    }
}
pub async fn request(path: &Path, unit: Unit) -> Reply {
    timeout(Duration::from_secs(4), async {
        let mut s = UnixStream::connect(path)
            .await
            .map_err(|_| Failure::Extraction)?;
        send(&mut s, &unit).await.map_err(|_| Failure::Extraction)?;
        receive(&mut s, LIMIT)
            .await
            .map_err(|_| Failure::Extraction)?
    })
    .await
    .unwrap_or(Err(Failure::Timeout))
}
