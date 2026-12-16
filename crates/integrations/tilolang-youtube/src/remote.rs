//! The service as an instance's YouTube origin reaches it: the YouTube connector process the
//! system runs for the app ([`crate::connector`]), over the socket the session handed the
//! instance. The instance's process holds no network; it asks, and takes in what YouTube
//! answered.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tilo_socket::Stream;

use crate::service::{
    Branding, CaptionsPage, ChannelPage, CommentsPage, NextPage, PlaylistPage, SearchFilter,
    SearchPage, SegmentPage, Service, ServiceError, TrendingPage, Votes,
};
use crate::wire::{self, Ask, FromConnector};

/// [`Service`] over the socket to the YouTube connector process.
pub struct RemoteService {
    stream: Mutex<Stream>,
    /// The id the next question is asked under.
    next: AtomicU64,
}

impl RemoteService {
    /// The service at the far end of `stream`.
    #[must_use]
    pub fn new(stream: Stream) -> Self {
        Self {
            stream: Mutex::new(stream),
            next: AtomicU64::new(1),
        }
    }

    /// Ask the connector `ask` and wait for what it says about it.
    fn ask(&self, ask: &Ask) -> Result<FromConnector, ServiceError> {
        let request = wire::request_of(ask);
        let mut stream = self
            .stream
            .lock()
            .map_err(|_| ServiceError("the YouTube connector is unusable".to_owned()))?;
        wire::write(&mut *stream, ask).map_err(|error| unanswered(&error))?;
        loop {
            match wire::read::<FromConnector>(&mut *stream) {
                Ok(Some(answer)) if answer.request_of() == request => return Ok(answer),
                // What belongs to another question is not this one's: it was answered twice.
                Ok(Some(_)) => {}
                Ok(None) => {
                    return Err(not_running());
                }
                Err(error) => {
                    return Err(unanswered(&error));
                }
            }
        }
    }

    /// Ask `ask`, and take what it answers with `found`: a failure is why it could not answer,
    /// and an answer of another kind than the question is a fault.
    fn answered<T>(
        &self,
        ask: &Ask,
        found: impl FnOnce(FromConnector) -> Option<T>,
    ) -> Result<T, ServiceError> {
        match self.ask(ask)? {
            FromConnector::Failed { reason, .. } => Err(ServiceError(reason)),
            answer => {
                let said = wire::kind_of(&answer);
                found(answer).ok_or_else(|| {
                    ServiceError(format!(
                        "the YouTube connector answered {said} to another question"
                    ))
                })
            }
        }
    }
}

/// Why a question went unanswered because the connector is not there: a connection whose far end
/// is gone is a connector that is not running, and it says so rather than in the socket's words.
/// The app reads this as why YouTube cannot be reached, where the connector never started at all.
fn not_running() -> ServiceError {
    ServiceError("the YouTube connector is not running".to_owned())
}

/// Why the connector did not answer `error`: [`not_running`] for a connection that ended, and the
/// socket's own words for anything else.
fn unanswered(error: &std::io::Error) -> ServiceError {
    match error.kind() {
        std::io::ErrorKind::BrokenPipe
        | std::io::ErrorKind::ConnectionReset
        | std::io::ErrorKind::UnexpectedEof
        | std::io::ErrorKind::NotConnected => not_running(),
        _ => ServiceError(format!("the YouTube connector failed: {error}")),
    }
}

impl Service for RemoteService {
    fn search(&self, query: &str, filter: &SearchFilter) -> Result<SearchPage, ServiceError> {
        self.answered(
            &Ask::Search {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                query: query.to_owned(),
                filter: filter.clone(),
            },
            |answer| match answer {
                FromConnector::Search { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn channel(&self, key: &str) -> Result<ChannelPage, ServiceError> {
        self.answered(
            &Ask::Channel {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
            },
            |answer| match answer {
                FromConnector::Channel { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn playlist(&self, key: &str) -> Result<PlaylistPage, ServiceError> {
        self.answered(
            &Ask::Playlist {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
            },
            |answer| match answer {
                FromConnector::Playlist { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn trending(&self) -> Result<TrendingPage, ServiceError> {
        self.answered(
            &Ask::Trending {
                request: self.next.fetch_add(1, Ordering::Relaxed),
            },
            |answer| match answer {
                FromConnector::Trending { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn stream(&self, key: &str, quality: &str) -> Result<String, ServiceError> {
        self.answered(
            &Ask::Stream {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
                quality: quality.to_owned(),
            },
            |answer| match answer {
                FromConnector::Stream { url, .. } => Some(url),
                _ => None,
            },
        )
    }

    fn comments(&self, key: &str) -> Result<CommentsPage, ServiceError> {
        self.answered(
            &Ask::Comments {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
            },
            |answer| match answer {
                FromConnector::Comments { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn segments(&self, key: &str) -> Result<SegmentPage, ServiceError> {
        self.answered(
            &Ask::Segments {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
            },
            |answer| match answer {
                FromConnector::Segments { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn branding(&self, key: &str) -> Result<Branding, ServiceError> {
        self.answered(
            &Ask::Branding {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
            },
            |answer| match answer {
                FromConnector::Branding { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn votes(&self, key: &str) -> Result<Votes, ServiceError> {
        self.answered(
            &Ask::Votes {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
            },
            |answer| match answer {
                FromConnector::Votes { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn captions(&self, key: &str, language: &str) -> Result<CaptionsPage, ServiceError> {
        self.answered(
            &Ask::Captions {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
                language: language.to_owned(),
            },
            |answer| match answer {
                FromConnector::Captions { page, .. } => Some(page),
                _ => None,
            },
        )
    }

    fn next(&self, key: &str) -> Result<NextPage, ServiceError> {
        self.answered(
            &Ask::Next {
                request: self.next.fetch_add(1, Ordering::Relaxed),
                key: key.to_owned(),
            },
            |answer| match answer {
                FromConnector::Next { page, .. } => Some(page),
                _ => None,
            },
        )
    }
}
