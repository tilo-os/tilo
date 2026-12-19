//! A member copy can name a package before its link can carry the first want.
//! Wake the follower to read the current tree, never queue a release for later.

use std::collections::BTreeMap;
use std::sync::Arc;

use tilo_workspace_service::content::{ContentNews, ContentState, CrdtRoute, RouteContent};
use tokio::sync::{mpsc, watch};

#[derive(Default)]
pub(super) struct Fetches {
    active: BTreeMap<(String, String), Fetch>,
    waiting: Vec<watch::Receiver<bool>>,
    pub(super) opening: bool,
}

struct Fetch {
    content: Arc<RouteContent>,
    route: CrdtRoute,
    file: String,
    order: Option<u64>,
    news: mpsc::UnboundedReceiver<ContentNews>,
    link: Option<watch::Receiver<bool>>,
    current: bool,
}

impl Drop for Fetch {
    fn drop(&mut self) {
        if let Some(order) = self.order {
            self.content.forget(&self.route, &self.file, order);
        }
    }
}

impl Fetch {
    async fn arrived(&mut self) {
        while let Some(news) = self.news.recv().await {
            if news.hash == self.file && news.state == ContentState::Resolved {
                return;
            }
        }
    }
}

impl Fetches {
    pub(super) fn begin(&mut self) {
        self.opening = false;
        self.waiting.clear();
        for fetch in self.active.values_mut() {
            fetch.current = false;
        }
    }

    pub(super) fn finish(&mut self) {
        self.active.retain(|_, fetch| fetch.current);
    }

    pub(super) fn ask(
        &mut self,
        content: Arc<RouteContent>,
        route: CrdtRoute,
        file: String,
        link: Option<watch::Receiver<bool>>,
    ) {
        if let Some(up) = &link {
            self.waiting.push(up.clone());
            if !matches!(up.has_changed(), Ok(false)) || !*up.borrow() {
                return;
            }
        }
        let key = (route.cluster_id.clone(), route.app_id.clone());
        if let Some(fetch) = self.active.get_mut(&key)
            && fetch.file == file
            && match (&fetch.link, &link) {
                (Some(old), Some(new)) => old.same_channel(new),
                (None, None) => true,
                _ => false,
            }
        {
            fetch.current = true;
            return;
        }
        self.active.remove(&key);
        let news = content.subscribe(&route);
        let order = content.want(&route, &file);
        self.active.insert(
            key,
            Fetch {
                content,
                route,
                file,
                order,
                news,
                link,
                current: true,
            },
        );
    }

    // Content is already on the shelf when Resolved arrives. Read the release and
    // trust lists again before taking it through the ordinary local install path.
    pub(super) async fn changed(&mut self) {
        use futures::{StreamExt as _, stream::FuturesUnordered};

        let mut links: FuturesUnordered<_> = self
            .waiting
            .iter_mut()
            .map(watch::Receiver::changed)
            .collect();
        let mut arrivals: FuturesUnordered<_> =
            self.active.values_mut().map(Fetch::arrived).collect();
        tokio::select! {
            Some(_) = links.next() => {}
            Some(()) = arrivals.next() => {}
            else => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;
    use tilo_workspace_service::content::fixtures::hosts;

    use super::*;

    #[test]
    fn list_before_link_and_link_before_list_each_ask_once() {
        for ready in [false, true] {
            let pair = hosts(true, true);
            let route = CrdtRoute::app("app".to_owned(), "workspace".to_owned());
            let bytes = b"fictional package";
            let file = blake3::hash(bytes).to_hex().to_string();
            pair.a.offer(&route, &file, bytes).unwrap();
            let (link, _) = watch::channel(ready);
            let mut fetches = Fetches::default();
            let scan = |fetches: &mut Fetches| {
                fetches.begin();
                fetches.ask(
                    pair.b.clone(),
                    route.clone(),
                    file.clone(),
                    Some(link.subscribe()),
                );
                fetches.finish();
            };
            if !ready {
                scan(&mut fetches);
                assert!(fetches.changed().now_or_never().is_none());
                assert!(pair.wire_b.sent.lock().unwrap().is_empty());
                link.send_replace(true);
                assert!(fetches.changed().now_or_never().is_some());
                assert!(pair.wire_b.sent.lock().unwrap().is_empty());
            }
            scan(&mut fetches);
            assert!(fetches.changed().now_or_never().is_some());
            assert_eq!(
                pair.b.kept(&route, &file).as_deref(),
                Some(bytes.as_slice())
            );
            assert_eq!(*pair.wire_b.sent.lock().unwrap(), [format!("want {file}")]);
        }
    }

    #[test]
    fn only_the_current_member_and_file_are_asked_and_a_removed_want_is_forgotten() {
        let pair = hosts(true, false);
        let route = CrdtRoute::app("app".to_owned(), "first".to_owned());
        let next = CrdtRoute::app("app".to_owned(), "second".to_owned());
        let old = blake3::hash(b"old").to_hex().to_string();
        let new = blake3::hash(b"new").to_hex().to_string();
        pair.a.offer(&next, &new, b"new").unwrap();
        let (first, _) = watch::channel(false);
        let mut fetches = Fetches::default();
        fetches.ask(
            pair.b.clone(),
            route.clone(),
            old.clone(),
            Some(first.subscribe()),
        );
        first.send_replace(true);
        assert!(fetches.changed().now_or_never().is_some());
        fetches.begin();
        fetches.finish();
        assert!(pair.wire_b.sent.lock().unwrap().is_empty());
        let (second, _) = watch::channel(true);
        for _ in 0..2 {
            fetches.begin();
            fetches.ask(
                pair.b.clone(),
                next.clone(),
                new.clone(),
                Some(second.subscribe()),
            );
            fetches.finish();
            second.send_replace(true);
        }
        assert_eq!(*pair.wire_b.sent.lock().unwrap(), [format!("want {new}")]);
        assert!(pair.b.kept(&next, &new).is_none());
        assert!(!pair.b.expecting(&route, &old));
        fetches.begin();
        fetches.finish();
        assert!(!pair.b.expecting(&next, &new));
    }

    #[test]
    fn a_replaced_link_or_release_cannot_deliver_the_previous_file() {
        let pair = hosts(true, true);
        let route = CrdtRoute::app("app".to_owned(), "workspace".to_owned());
        let old = blake3::hash(b"old").to_hex().to_string();
        let new = blake3::hash(b"new").to_hex().to_string();
        let (first, stale) = watch::channel(true);
        let mut fetches = Fetches::default();
        fetches.ask(
            pair.b.clone(),
            route.clone(),
            old.clone(),
            Some(stale.clone()),
        );
        assert!(pair.b.expecting(&route, &old));
        assert!(pair.b.kept(&route, &old).is_none());
        drop(first);
        assert!(fetches.changed().now_or_never().is_some());
        fetches.begin();
        fetches.ask(pair.b.clone(), route.clone(), old.clone(), Some(stale));
        fetches.finish();
        assert!(!pair.b.expecting(&route, &old));
        let (second, joining) = watch::channel(false);
        fetches.begin();
        fetches.ask(pair.b.clone(), route.clone(), old.clone(), Some(joining));
        fetches.finish();
        pair.a.offer(&route, &old, b"old").unwrap();
        pair.a.offer(&route, &new, b"new").unwrap();
        assert!(pair.b.kept(&route, &old).is_none());
        second.send_replace(true);
        assert!(fetches.changed().now_or_never().is_some());
        fetches.begin();
        fetches.ask(
            pair.b.clone(),
            route.clone(),
            new.clone(),
            Some(second.subscribe()),
        );
        fetches.finish();
        assert_eq!(
            *pair.wire_b.sent.lock().unwrap(),
            [format!("want {old}"), format!("want {new}")]
        );
        assert!(pair.b.kept(&route, &old).is_none());
        assert_eq!(
            pair.b.kept(&route, &new).as_deref(),
            Some(b"new".as_slice())
        );
    }
}
