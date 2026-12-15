use super::Report;
use neuzot_ui::{
    Color,
    charts::{self, ModelValue, Pixmap},
    glass::RasterImage,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Tokens,
    Rate,
    Cost,
    Share,
    Runs,
    Hours,
}

impl Metric {
    pub const ALL: [Self; 6] = [
        Self::Tokens,
        Self::Rate,
        Self::Cost,
        Self::Share,
        Self::Runs,
        Self::Hours,
    ];
}

// Categorical series follow the sprites' lilac, ice blue and gold details.
pub fn pigment(index: usize, light: bool) -> [u8; 3] {
    let colors = if light {
        [0x7841bd, 0x1465b0, 0x986000, 0x0a7e70, 0xb13d62, 0x565797]
    } else {
        [0xc5a3ff, 0x76c9ff, 0xffcf78, 0x67e2c0, 0xff91b2, 0x999cff]
    };
    let c: u32 = colors[index % colors.len()];
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

fn decode(data: &[u8]) -> Option<RasterImage> {
    let mut reader = png::Decoder::new(data).read_info().ok()?;
    let mut rgba = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut rgba).ok()?;
    RasterImage::new(info.width, info.height, rgba)
}

static PORTRAITS: std::sync::OnceLock<[Option<RasterImage>; 2]> = std::sync::OnceLock::new();

pub fn load_portraits() {
    PORTRAITS.get_or_init(|| {
        [
            decode(include_bytes!("../../../assets/agents/astra.png")),
            decode(include_bytes!("../../../assets/agents/neon.png")),
        ]
    });
}

pub fn portrait(lane: usize) -> Option<&'static RasterImage> {
    PORTRAITS.get()?.get(lane)?.as_ref()
}

#[derive(Clone, Debug, Default)]
pub struct Pictures {
    pub charts: [Option<RasterImage>; 6],
}

impl Pictures {
    pub(super) fn prepare(report: &Report) -> Self {
        Self {
            charts: Metric::ALL.map(|metric| plot(report, metric)),
        }
    }
}

fn plot(report: &Report, metric: Metric) -> Option<RasterImage> {
    let color = |i| {
        let [r, g, b] = pigment(i, report.query.light);
        let [r, g, b, a] = crate::theme::srgb_hex_to_linear(r, g, b, 1.);
        Color::rgba(r, g, b, a)
    };
    let (w, h) = match metric {
        Metric::Hours => (336, 98),
        Metric::Tokens | Metric::Rate => (256, 72),
        Metric::Share => (256, 256),
        _ => (400, 100),
    };
    let mut pix = Pixmap::new(w, h)?;
    match metric {
        Metric::Tokens | Metric::Rate if report.models.is_empty() => return None,
        Metric::Tokens => {
            let values: Vec<_> = report.trend.iter().map(|v| *v as f64).collect();
            charts::sparkline::draw(&mut pix, &values, color(0));
        }
        Metric::Rate => charts::area::draw(&mut pix, &report.rate, color(1)),
        Metric::Cost | Metric::Share => {
            let values: Vec<_> = report
                .models
                .iter()
                .map(|m| ModelValue {
                    value: if metric == Metric::Cost {
                        m.cost.unwrap_or(f64::NAN)
                    } else {
                        m.tokens as f64
                    },
                    color: color(m.color),
                })
                .collect();
            if !values.iter().any(|m| m.value > 0.) {
                return None;
            }
            if metric == Metric::Cost {
                charts::bar::draw(&mut pix, &values);
            } else {
                charts::donut::draw(&mut pix, &values);
            }
        }
        Metric::Runs => {
            if report.runs.is_empty() {
                return None;
            }
            let last = report.now + 1;
            let span = report.query.seconds();
            let runs: Vec<_> = report
                .runs
                .iter()
                .map(|r| charts::timeline::Run {
                    lane: r.lane,
                    start: r.start,
                    end: Some(r.end + 1),
                    color: color(r.lane),
                })
                .collect();
            charts::timeline::draw(&mut pix, last.saturating_sub(span)..last, 2, &runs);
        }
        Metric::Hours => {
            if report.heat.iter().flatten().all(Option::is_none) {
                return None;
            }
            charts::heatmap::draw(&mut pix, &report.heat, color(0));
        }
    }
    charts::raster(&pix)
}
