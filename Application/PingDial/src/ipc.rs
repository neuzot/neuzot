//! One Mouse connection owns at most one live gesture. Only the input side can
//! commit a choice, including a quick flick released before the first frame.
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::time::{Duration, Instant};

use neuzot_pingdial::{
    overlay::{OverlayApp, OverlayCmd},
    selection::{Outcome, Selection},
    settings::Settings,
};
use neuzot_proto::pingdial::{Link, Message};
use wayland_client::Connection;

enum Phase {
    Prepared,
    Open { shown: bool },
    AwaitingCommit(Instant),
}

struct Gesture {
    phase: Phase,
    selection: Selection,
    dead_px: u16,
}

impl Gesture {
    fn select(&mut self, dx: f32, dy: f32) -> i32 {
        self.selection
            .select(dx, dy, self.dead_px)
            .map_or(-1, i32::from)
    }
}

pub struct Peer {
    link: Link,
    last_id: u64,
    gesture: Option<Gesture>,
}

impl Peer {
    pub fn new(link: Link) -> Self {
        Self {
            link,
            last_id: 0,
            gesture: None,
        }
    }

    pub fn watch_fd(&self) -> io::Result<OwnedFd> {
        self.link.as_fd().try_clone_to_owned()
    }

    pub fn idle(&self) -> bool {
        self.gesture.is_none()
    }

    pub fn abort(&mut self, app: &mut OverlayApp, conn: &Connection) {
        if self.gesture.take().is_some() {
            app.handle_cmd(OverlayCmd::Cancel { id: self.last_id }, conn);
        }
    }

    pub fn dispatch(
        &mut self,
        app: &mut OverlayApp,
        conn: &Connection,
        layout: Option<Settings>,
    ) -> io::Result<()> {
        // A Wayland configure or close can arrive without another input message.
        self.check_overlay(app, conn)?;
        // Level-triggered polling schedules remaining data again after Wayland
        // has had a chance to deliver configure, close and buffer events.
        for _ in 0..32 {
            let Some(message) = self.link.recv()? else {
                break;
            };
            self.handle(message, app, conn, layout)?;
            self.check_overlay(app, conn)?;
            // Never stack multiple synchronous compositor lookups in one turn.
            if matches!(message, Message::Prepare { .. } | Message::Commit { .. }) {
                break;
            }
        }
        Ok(())
    }

    fn check_overlay(&mut self, app: &mut OverlayApp, conn: &Connection) -> io::Result<()> {
        let Some(gesture) = self.gesture.as_mut() else {
            return Ok(());
        };
        let id = self.last_id;
        if !app.ready(id) {
            let reply = if matches!(gesture.phase, Phase::Prepared) {
                Message::Native { id }
            } else {
                Message::Cancel { id }
            };
            self.gesture = None;
            return self.link.send(reply);
        }
        match &mut gesture.phase {
            Phase::Open { shown } if !*shown && app.shown(id) => {
                *shown = true;
                self.link.send(Message::Shown { id })?;
            }
            // Bound retained choices even if a connected client goes silent.
            Phase::AwaitingCommit(start) if start.elapsed() >= Duration::from_secs(1) => {
                self.abort(app, conn);
            }
            _ => {}
        }
        Ok(())
    }

    fn handle(
        &mut self,
        message: Message,
        app: &mut OverlayApp,
        conn: &Connection,
        layout: Option<Settings>,
    ) -> io::Result<()> {
        let id = message.id();
        if let Message::Prepare { pressed_at_ns, .. } = message {
            if id <= self.last_id {
                return Ok(());
            }
            self.abort(app, conn);
            self.last_id = id;
            let Some(dial) = layout else {
                return self.link.send(Message::Native { id });
            };
            self.gesture = Some(Gesture {
                phase: Phase::Prepared,
                selection: Selection::default(),
                dead_px: dial.dead_px,
            });
            app.handle_cmd(
                OverlayCmd::Prepare {
                    id,
                    pressed_at: pressed_at_ns,
                    dial,
                },
                conn,
            );
            return Ok(());
        }

        let Some(gesture) = self.gesture.as_mut().filter(|_| id == self.last_id) else {
            return Ok(());
        };
        match message {
            Message::Abort { .. } => self.abort(app, conn),
            Message::Open {
                dx,
                dy,
                recognized_ns,
                ..
            } if matches!(gesture.phase, Phase::Prepared) => {
                gesture.phase = Phase::Open { shown: false };
                let active_idx = gesture.select(dx, dy);
                app.handle_cmd(
                    OverlayCmd::Show {
                        id,
                        active_idx,
                        recognized_ns,
                    },
                    conn,
                );
            }
            Message::Move { dx, dy, .. } if matches!(gesture.phase, Phase::Open { .. }) => {
                let active_idx = gesture.select(dx, dy);
                app.handle_cmd(OverlayCmd::Update { id, active_idx }, conn);
            }
            Message::Release { before_hold, .. } if matches!(gesture.phase, Phase::Open { .. }) => {
                let reply = match gesture.selection.finish(before_hold) {
                    Outcome::Execute(_) if app.can_commit(id) => {
                        app.hide(conn);
                        gesture.phase = Phase::AwaitingCommit(Instant::now());
                        return self.link.send(Message::Selected { id });
                    }
                    Outcome::Tap => Message::Native { id },
                    Outcome::Execute(_) | Outcome::Cancel => Message::Cancel { id },
                };
                self.abort(app, conn);
                self.link.send(reply)?;
            }
            Message::Commit { .. } if matches!(gesture.phase, Phase::AwaitingCommit(_)) => {
                self.gesture = None;
                app.handle_cmd(OverlayCmd::Commit { id }, conn);
            }
            _ => {} // Stale, duplicate or out-of-order message.
        }
        Ok(())
    }
}
