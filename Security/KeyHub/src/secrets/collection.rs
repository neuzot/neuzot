use super::*;

enum Target {
    Id(u64),
    Alias(String),
}

pub(super) struct CollectionObject(Shared, Target);

pub(super) fn paths(db: &Database, cid: u64) -> Vec<Path> {
    let mut result = vec![collection_path(cid)];
    if cid == SESSION {
        result.push(alias_path("session"));
    }
    for (alias, &id) in &db.aliases {
        if id == cid {
            result.push(alias_path(alias));
        }
    }
    result
}

pub(super) enum Event {
    Created,
    Changed,
    Deleted,
}

pub(super) async fn notify(
    conn: &Connection,
    db: &Database,
    cid: u64,
    id: u64,
    event: Event,
) -> Result<()> {
    let item = item_path(cid, id);
    for p in paths(db, cid) {
        let emitter = SignalEmitter::new(conn, &p)?;
        match event {
            Event::Created => CollectionObject::item_created(&emitter, &item).await?,
            Event::Changed => CollectionObject::item_changed(&emitter, &item).await?,
            Event::Deleted => CollectionObject::item_deleted(&emitter, &item).await?,
        }
        invalidate(conn, &p, COLLECTION, &["Items", "Modified"]).await;
    }
    if matches!(event, Event::Changed) {
        invalidate(conn, &item, ITEM, &["Label", "Attributes", "Modified"]).await;
    }
    Service::collection_changed(&SignalEmitter::new(conn, ROOT)?, &collection_path(cid)).await?;
    Ok(())
}

impl CollectionObject {
    pub async fn register(conn: &Connection, shared: &Shared, id: u64) -> Result<()> {
        conn.object_server()
            .at(collection_path(id), Self(shared.clone(), Target::Id(id)))
            .await?;
        Ok(())
    }

    pub async fn register_alias(conn: &Connection, shared: &Shared, name: &str) -> Result<()> {
        if !valid_alias(name) {
            return Err(Error::InvalidArgs);
        }
        conn.object_server()
            .at(
                alias_path(name),
                Self(shared.clone(), Target::Alias(name.into())),
            )
            .await?;
        Ok(())
    }

    fn resolve<'a>(&self, db: &'a Database) -> Result<(u64, &'a vault::Collection)> {
        let id = match &self.1 {
            Target::Id(id) => *id,
            Target::Alias(alias) => db.alias(alias).ok_or(Error::NoSuchObject)?,
        };
        Ok((id, db.get(id).ok_or(Error::NoSuchObject)?))
    }
}

#[interface(name = "org.freedesktop.Secret.Collection")]
impl CollectionObject {
    #[zbus(property)]
    async fn items(&self) -> fdo::Result<Vec<Path>> {
        let state = self.0.lock().await;
        let (cid, col) = self.resolve(state.vault.data())?;
        Ok(col.items.keys().map(|&id| item_path(cid, id)).collect())
    }

    #[zbus(property(emits_changed_signal = "invalidates"))]
    async fn label(&self) -> fdo::Result<String> {
        Ok(self
            .resolve(self.0.lock().await.vault.data())?
            .1
            .label
            .clone())
    }

    #[zbus(property)]
    async fn set_label(
        &self,
        value: String,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        if value.len() > 4096 {
            return Err(Error::InvalidArgs.into());
        }
        let mut state = self.0.lock().await;
        state.unlocked()?;
        let (cid, _) = self.resolve(state.vault.data())?;
        state
            .vault
            .edit(cid != SESSION, |data, _| {
                let col = data.change(cid)?;
                col.label = value;
                col.modified = vault::now();
                Ok(())
            })
            .map_err(Error::from)?;
        for p in paths(state.vault.data(), cid) {
            invalidate(conn, &p, COLLECTION, &["Label", "Modified"]).await;
        }
        Service::collection_changed(&SignalEmitter::new(conn, ROOT)?, &collection_path(cid))
            .await?;
        Ok(())
    }

    #[zbus(property)]
    async fn locked(&self) -> bool {
        self.0.lock().await.vault.locked()
    }

    #[zbus(property)]
    async fn created(&self) -> fdo::Result<u64> {
        Ok(self.resolve(self.0.lock().await.vault.data())?.1.created)
    }

    #[zbus(property)]
    async fn modified(&self) -> fdo::Result<u64> {
        Ok(self.resolve(self.0.lock().await.vault.data())?.1.modified)
    }

    async fn search_items(&self, attributes: Attributes) -> Result<Vec<Path>> {
        if !valid_attrs(&attributes) {
            return Err(Error::InvalidArgs);
        }
        let state = self.0.lock().await;
        let (cid, col) = self.resolve(state.vault.data())?;
        Ok(search(col, cid, &attributes))
    }

    async fn create_item(
        &self,
        mut properties: Props,
        secret: WireSecret,
        replace: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(Path, Path)> {
        let label = label(&mut properties, ITEM)?.unwrap_or_default();
        let attrs = properties
            .remove("org.freedesktop.Secret.Item.Attributes")
            .map(|a| HashMap::<String, String>::try_from(a).map_err(|_| Error::InvalidArgs))
            .transpose()?
            .unwrap_or_default()
            .into_iter()
            .collect();
        if !properties.is_empty() || !valid_attrs(&attrs) {
            return Err(Error::InvalidArgs);
        }
        let mut state = self.0.lock().await;
        state.unlocked()?;
        let (cid, _) = self.resolve(state.vault.data())?;
        let (mime, value) = state.decode(secret, owner(&header)?)?;
        let input = vault::ItemInput {
            label,
            attrs,
            mime,
            value,
        };
        let (id, fresh) = state
            .vault
            .edit(cid != SESSION, |db, key| db.put(key, cid, input, replace))?;
        let event = if fresh {
            ItemObject::register(conn, &self.0, cid, id).await?;
            Event::Created
        } else {
            Event::Changed
        };
        notify(conn, state.vault.data(), cid, id, event).await?;
        Ok((item_path(cid, id), none()))
    }

    async fn delete(&self, #[zbus(connection)] conn: &Connection) -> Result<Path> {
        let mut state = self.0.lock().await;
        state.unlocked()?;
        let (cid, col) = self.resolve(state.vault.data())?;
        // Never allow an application to silently erase the login or session keyring.
        if cid == LOGIN || cid == SESSION || state.vault.data().alias("default") == Some(cid) {
            return Err(Error::AccessDenied);
        }
        let ids: Vec<_> = col.items.keys().copied().collect();
        let objects = paths(state.vault.data(), cid);
        state.vault.edit(true, |db, _| {
            db.collections.remove(&cid);
            db.aliases.retain(|_, id| *id != cid);
            Ok(())
        })?;
        for id in ids {
            conn.object_server()
                .remove::<ItemObject, _>(item_path(cid, id))
                .await?;
        }
        for p in objects {
            conn.object_server().remove::<Self, _>(p).await?;
        }
        Service::collection_deleted(&SignalEmitter::new(conn, ROOT)?, &collection_path(cid))
            .await?;
        invalidate(conn, &path(ROOT), SERVICE, &["Collections"]).await;
        Ok(none())
    }

    #[zbus(signal)]
    pub async fn item_created(emitter: &SignalEmitter<'_>, item: &Path) -> zbus::Result<()>;
    #[zbus(signal)]
    pub async fn item_changed(emitter: &SignalEmitter<'_>, item: &Path) -> zbus::Result<()>;
    #[zbus(signal)]
    pub async fn item_deleted(emitter: &SignalEmitter<'_>, item: &Path) -> zbus::Result<()>;
}
