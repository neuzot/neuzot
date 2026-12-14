use super::*;

pub(super) struct ItemObject {
    shared: Shared,
    cid: u64,
    id: u64,
}

impl ItemObject {
    pub async fn register(conn: &Connection, shared: &Shared, cid: u64, id: u64) -> Result<()> {
        conn.object_server()
            .at(
                item_path(cid, id),
                Self {
                    shared: shared.clone(),
                    cid,
                    id,
                },
            )
            .await?;
        Ok(())
    }

    fn resolve<'a>(&self, db: &'a Database) -> Result<&'a vault::Item> {
        db.get(self.cid)
            .and_then(|c| c.items.get(&self.id))
            .ok_or(Error::NoSuchObject)
    }

    async fn change(
        &self,
        conn: &Connection,
        f: impl FnOnce(&mut vault::Item, &crypto::Key) -> io::Result<()>,
    ) -> Result<()> {
        let mut state = self.shared.lock().await;
        state.unlocked()?;
        self.resolve(state.vault.data())?;
        state.vault.edit(self.cid != SESSION, |db, key| {
            let col = db.change(self.cid)?;
            let item = col.items.get_mut(&self.id).ok_or_else(crypto::invalid)?;
            f(item, key)?;
            item.modified = vault::now();
            col.modified = item.modified;
            Ok(())
        })?;
        collection::notify(
            conn,
            state.vault.data(),
            self.cid,
            self.id,
            collection::Event::Changed,
        )
        .await
    }
}

#[interface(name = "org.freedesktop.Secret.Item")]
impl ItemObject {
    #[zbus(property)]
    async fn locked(&self) -> bool {
        self.shared.lock().await.vault.locked()
    }

    #[zbus(property(emits_changed_signal = "invalidates"))]
    async fn label(&self) -> fdo::Result<String> {
        Ok(self
            .resolve(self.shared.lock().await.vault.data())?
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
        self.change(conn, |item, _| {
            item.label = value;
            Ok(())
        })
        .await?;
        Ok(())
    }

    #[zbus(property(emits_changed_signal = "invalidates"))]
    async fn attributes(&self) -> fdo::Result<Attributes> {
        Ok(self
            .resolve(self.shared.lock().await.vault.data())?
            .attrs
            .clone())
    }

    #[zbus(property)]
    async fn set_attributes(
        &self,
        value: Attributes,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        if !valid_attrs(&value) {
            return Err(Error::InvalidArgs.into());
        }
        self.change(conn, |item, _| {
            item.attrs = value;
            item.imported_content_type = false;
            Ok(())
        })
        .await?;
        Ok(())
    }

    #[zbus(property)]
    async fn created(&self) -> fdo::Result<u64> {
        Ok(self.resolve(self.shared.lock().await.vault.data())?.created)
    }

    #[zbus(property)]
    async fn modified(&self) -> fdo::Result<u64> {
        Ok(self
            .resolve(self.shared.lock().await.vault.data())?
            .modified)
    }

    async fn get_secret(
        &self,
        session: Path,
        #[zbus(header)] header: Header<'_>,
    ) -> Result<(WireSecret,)> {
        Ok((self
            .shared
            .lock()
            .await
            .encode(self.cid, self.id, &session, owner(&header)?)?,))
    }

    async fn set_secret(
        &self,
        secret: WireSecret,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let (mime, value) = self.shared.lock().await.decode(secret, owner(&header)?)?;
        self.change(conn, |item, key| {
            item.mime = mime;
            item.set(self.id, key, &value)
        })
        .await
    }

    async fn delete(&self, #[zbus(connection)] conn: &Connection) -> Result<Path> {
        let mut state = self.shared.lock().await;
        state.unlocked()?;
        self.resolve(state.vault.data())?;
        state.vault.edit(self.cid != SESSION, |db, _| {
            let col = db.change(self.cid)?;
            col.items.remove(&self.id);
            col.modified = vault::now();
            Ok(())
        })?;
        conn.object_server()
            .remove::<Self, _>(item_path(self.cid, self.id))
            .await?;
        collection::notify(
            conn,
            state.vault.data(),
            self.cid,
            self.id,
            collection::Event::Deleted,
        )
        .await?;
        Ok(none())
    }
}
