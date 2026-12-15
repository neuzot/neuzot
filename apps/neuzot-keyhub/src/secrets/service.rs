use super::*;

pub(super) struct Session(pub Shared, pub Path);

#[interface(name = "org.freedesktop.Secret.Session")]
impl Session {
    async fn close(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let mut state = self.0.lock().await;
        state.session(&self.1, owner(&header)?)?;
        state.sessions.remove(&self.1);
        conn.object_server().remove::<Session, _>(&self.1).await?;
        Ok(())
    }
}

pub(super) struct Service(pub Shared);

#[interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    async fn open_session(
        &self,
        algorithm: &str,
        input: OwnedValue,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(OwnedValue, Path)> {
        let sender = owner(&header)?;
        let mut state = self.0.lock().await;
        if state.sessions.len() >= 1024
            || state
                .sessions
                .values()
                .filter(|s| s.owner == sender)
                .count()
                >= 32
        {
            return Err(Error::LimitsExceeded);
        }
        let (transport, output) = match algorithm {
            "plain" if <&str>::try_from(&input).is_ok_and(str::is_empty) => {
                (Transport::Plain, Value::from(""))
            }
            "plain" => return Err(Error::InvalidArgs),
            crypto::DH => {
                let peer = Vec::<u8>::try_from(input).map_err(|_| Error::InvalidArgs)?;
                let (key, public) = crypto::Exchange::new().map_err(|_| Error::Failed)?;
                (
                    key.agree(&peer).map_err(|_| Error::InvalidArgs)?,
                    Value::from(public),
                )
            }
            _ => return Err(Error::NotSupported),
        };
        let p = state.next("session");
        let object = Session(self.0.clone(), p.clone());
        conn.object_server().at(&p, object).await?;
        state.sessions.insert(
            p.clone(),
            Client {
                owner: sender.into(),
                transport,
            },
        );
        Ok((output.try_into_owned().map_err(|_| Error::Failed)?, p))
    }

    #[zbus(property)]
    async fn collections(&self) -> Vec<Path> {
        self.0
            .lock()
            .await
            .vault
            .data()
            .all()
            .map(|(id, _)| collection_path(id))
            .collect()
    }

    async fn create_collection(
        &self,
        mut properties: Props,
        alias: &str,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(Path, Path)> {
        if !alias.is_empty() && !valid_alias(alias) {
            return Err(Error::InvalidArgs);
        }
        let name = label(&mut properties, COLLECTION)?;
        if !properties.is_empty() {
            return Err(Error::InvalidArgs);
        }
        let mut state = self.0.lock().await;
        state.unlocked()?;
        let existing = state.vault.data().alias(alias);
        if existing.is_none() && state.vault.data().collections.len() >= 256 {
            return Err(Error::LimitsExceeded);
        }
        let id = state.vault.edit(existing != Some(SESSION), |db, _| {
            if let Some(id) = existing {
                if let Some(name) = name {
                    let col = db.change(id)?;
                    col.label = name;
                    col.modified = vault::now();
                }
                return Ok(id);
            }
            let id = db.next()?;
            db.collections
                .insert(id, vault::Collection::new(name.unwrap_or_default()));
            if !alias.is_empty() {
                db.aliases.insert(alias.into(), id);
            }
            Ok(id)
        })?;
        let p = collection_path(id);
        let emitter = SignalEmitter::new(conn, ROOT)?;
        if existing.is_none() {
            CollectionObject::register(conn, &self.0, id).await?;
            if !alias.is_empty() {
                CollectionObject::register_alias(conn, &self.0, alias).await?;
            }
            Self::collection_created(&emitter, &p).await?;
            invalidate(conn, &path(ROOT), SERVICE, &["Collections"]).await;
        } else {
            Self::collection_changed(&emitter, &p).await?;
            invalidate(conn, &p, COLLECTION, &["Label", "Modified"]).await;
        }
        Ok((p, none()))
    }

    async fn read_alias(&self, name: &str) -> Path {
        self.0
            .lock()
            .await
            .vault
            .data()
            .alias(name)
            .map(collection_path)
            .unwrap_or_else(none)
    }

    async fn set_alias(
        &self,
        name: &str,
        collection: Path,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        if !valid_alias(name) || name == "session" {
            return Err(Error::InvalidArgs);
        }
        let mut state = self.0.lock().await;
        state.unlocked()?;
        let old = state.vault.data().alias(name);
        let id = if collection == none() {
            None
        } else {
            let id = collection_id(state.vault.data(), &collection).ok_or(Error::NoSuchObject)?;
            if id == SESSION {
                return Err(Error::InvalidArgs);
            }
            Some(id)
        };
        if old == id {
            return Ok(());
        }
        if old.is_none() && state.vault.data().aliases.len() >= 256 {
            return Err(Error::LimitsExceeded);
        }
        state.vault.edit(true, |db, _| {
            if let Some(id) = id {
                db.aliases.insert(name.into(), id);
            } else {
                db.aliases.remove(name);
            }
            Ok(())
        })?;
        if id.is_none() {
            conn.object_server()
                .remove::<CollectionObject, _>(alias_path(name))
                .await?;
        } else if old.is_none() {
            CollectionObject::register_alias(conn, &self.0, name).await?;
        } else {
            invalidate(
                conn,
                &alias_path(name),
                COLLECTION,
                &["Items", "Label", "Created", "Modified", "Locked"],
            )
            .await;
        }
        Ok(())
    }

    async fn search_items(&self, attributes: Attributes) -> Result<(Vec<Path>, Vec<Path>)> {
        if !valid_attrs(&attributes) {
            return Err(Error::InvalidArgs);
        }
        let state = self.0.lock().await;
        let items = state
            .vault
            .data()
            .all()
            .flat_map(|(id, col)| search(col, id, &attributes))
            .collect();
        Ok(if state.vault.locked() {
            (Vec::new(), items)
        } else {
            (items, Vec::new())
        })
    }

    async fn get_secrets(
        &self,
        items: Vec<Path>,
        session: Path,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<HashMap<Path, WireSecret>> {
        let sender = owner(&header)?;
        let state = self.0.lock().await;
        state.session(&session, sender)?;
        let mut out = HashMap::new();
        if !state.vault.locked() {
            for p in items {
                if let Some((cid, id)) = item_id(state.vault.data(), &p)
                    && !out.contains_key(&p)
                {
                    out.insert(p, state.encode(cid, id, &session, sender)?);
                }
            }
        }
        Ok(out)
    }

    async fn lock(
        &self,
        objects: Vec<Path>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(Vec<Path>, Path)> {
        let mut state = self.0.lock().await;
        let objects = known_paths(state.vault.data(), objects);
        if !objects.is_empty() {
            state.seal()?;
            session::signal_lock(conn).await;
            locked_changed(conn, state.vault.data()).await;
        }
        Ok((objects, none()))
    }

    async fn unlock(
        &self,
        objects: Vec<Path>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(Vec<Path>, Path)> {
        let mut state = self.0.lock().await;
        let objects = known_paths(state.vault.data(), objects);
        if objects.is_empty() || !state.vault.locked() {
            return Ok((objects, none()));
        }
        let p = Prompt::register(conn, &self.0, &mut state, owner(&header)?, objects).await?;
        Ok((Vec::new(), p))
    }

    #[zbus(signal)]
    pub async fn collection_created(
        emitter: &SignalEmitter<'_>,
        collection: &Path,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    pub async fn collection_deleted(
        emitter: &SignalEmitter<'_>,
        collection: &Path,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    pub async fn collection_changed(
        emitter: &SignalEmitter<'_>,
        collection: &Path,
    ) -> zbus::Result<()>;
}

fn known_paths(db: &Database, paths: Vec<Path>) -> Vec<Path> {
    paths
        .into_iter()
        .filter(|p| collection_id(db, p).is_some() || item_id(db, p).is_some())
        .collect()
}

pub(super) async fn locked_changed(conn: &Connection, db: &Database) {
    for (cid, col) in db.all() {
        for p in collection::paths(db, cid) {
            invalidate(conn, &p, COLLECTION, &["Locked"]).await;
        }
        for &id in col.items.keys() {
            invalidate(conn, &item_path(cid, id), ITEM, &["Locked"]).await;
        }
    }
}
