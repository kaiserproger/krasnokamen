//! Cancellation-safe native admission: one FIFO queue, including reserved Leave.
use tokio::sync::mpsc::{OwnedPermit, Sender, error::TrySendError};

use crate::boundary::{ClientSettings, PlayerInput};
use crate::config::CoreError;
use mc_domain::ConnectionId;

/// An admitted edge session. Dropping it queues its native Leave exactly once.
/// The reserved slot keeps cleanup nonblocking even when ordinary input is full.
#[derive(Debug)]
pub struct PlayerSession {
    connection: ConnectionId,
    leave: Option<OwnedPermit<PlayerInput>>,
}

impl PlayerSession {
    const JOIN_INPUTS: usize = 4;
    /// Initial settings and Join, plus the independently held Leave permit.
    pub(super) const MIN_QUEUE_CAPACITY: usize = Self::JOIN_INPUTS + 1;

    pub(super) fn admit(
        sender: &Sender<PlayerInput>,
        connection: ConnectionId,
        uuid: uuid::Uuid,
        name: String,
        permission_level: u8,
        settings: ClientSettings,
    ) -> Result<Self, CoreError> {
        let ClientSettings {
            view_distance,
            locale,
            chat_visibility,
        } = settings;
        let leave = sender
            .clone()
            .try_reserve_owned()
            .map_err(|error| match error {
                TrySendError::Full(_) => CoreError::InputFull,
                TrySendError::Closed(_) => CoreError::TickStopped,
            })?;
        // Reserve all initial inputs before publishing any. A refused join
        // leaves no radius row behind, and no caller waits while holding credit.
        let mut inputs =
            sender
                .try_reserve_many(Self::JOIN_INPUTS)
                .map_err(|error| match error {
                    TrySendError::Full(_) => CoreError::InputFull,
                    TrySendError::Closed(_) => CoreError::TickStopped,
                })?;
        inputs
            .next()
            .expect("four reserved inputs")
            .send(PlayerInput::SetViewDistance {
                connection,
                view_distance,
            });
        inputs
            .next()
            .expect("second reserved input")
            .send(PlayerInput::SetLocale { connection, locale });
        inputs
            .next()
            .expect("third reserved input")
            .send(PlayerInput::SetChatVisibility {
                connection,
                visibility: chat_visibility,
            });
        inputs
            .next()
            .expect("fourth reserved input")
            .send(PlayerInput::Join {
                connection,
                uuid,
                name,
                permission_level,
            });
        Ok(Self {
            connection,
            leave: Some(leave),
        })
    }
}

impl Drop for PlayerSession {
    fn drop(&mut self) {
        if let Some(permit) = self.leave.take() {
            let sender = permit.send(PlayerInput::Leave {
                connection: self.connection,
            });
            if sender.is_closed() {
                tracing::debug!(
                    connection = self.connection.0,
                    "native session ended after core stopped"
                );
            }
        }
    }
}
