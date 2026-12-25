//! The label filter of the actor listings: an instance is listed when its address starts with the prefix and it has
//! every label of the filter with that value, across types; the order, the cursors and the limit stay as without
//! labels; a filter without labels lists as before. `list` and `list_records` list the same instances.

use std::collections::BTreeMap;

use crate::address::{ActorAddress, TypeName};
use crate::store::{ActorFilter, Backend, CreateResult, PageCursor};
use serde_json::json;

use crate::tests::conformance::env::*;
use crate::tests::conformance::fixture::{FixtureFactory, StoreFixture};

fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect()
}

/// Creates `ty/key` from outside with `pairs` as its labels, both types registered.
async fn labelled<F: StoreFixture>(t: &Env<F>, ty: &TypeName, key: &str, pairs: &[(&str, &str)]) -> ActorAddress {
    t.register_type(&TYPE).await;
    t.register_type(&OTHER).await;
    let address = ActorAddress::of(ty, key).expect("a valid address");
    let created = t.store().create_with(&address, json!({}), None, &labels(pairs)).await.unwrap();
    assert_eq!(created, CreateResult::Created);
    address
}

/// Every address `filter` lists, page by page of `limit`, after checking that `list_records` pages the same addresses
/// with the same cursors and that each record has the filter's labels.
async fn listed(store: &dyn Backend, filter: &ActorFilter, limit: usize) -> Vec<ActorAddress> {
    let mut all = Vec::new();
    let mut cursor: Option<PageCursor> = None;
    loop {
        let page = store.list(filter, cursor.as_ref(), limit).await.unwrap();
        let records = store.list_records(filter, cursor.as_ref(), limit).await.unwrap();
        let addresses: Vec<ActorAddress> = records.items.iter().map(|r| r.address.clone()).collect();
        assert_eq!(addresses, page.items, "list_records lists what list lists");
        assert_eq!(records.next, page.next, "with the same cursor");
        for record in &records.items {
            assert!(filter.labels.iter().all(|(n, v)| record.labels.get(n) == Some(v)), "{record:?} has the labels");
        }
        assert!(page.items.len() <= limit);
        all.extend(page.items);
        match page.next {
            Some(next) => cursor = Some(next),
            None => return all,
        }
    }
}

/// label filter - a filter without a prefix lists the matching instances of every type in address order, and a prefix
/// narrows it
pub async fn label_filter_lists_matching_instances_across_types<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let run_a = labelled(t, &TYPE, "a", &[("finding", "f1")]).await;
        let fetch_a = labelled(t, &OTHER, "a", &[("finding", "f1"), ("repo", "monorepo")]).await;
        let run_b = labelled(t, &TYPE, "b", &[("finding", "f2")]).await;
        let plain = t.new_actor(&TYPE, json!({})).await;
        let store = t.store();

        let f1 = ActorFilter::new().label("finding", "f1");
        assert_eq!(listed(&*store, &f1, 100).await, [run_a.clone(), fetch_a]);
        let narrowed = ActorFilter::prefix(format!("{}/", TYPE.as_str())).label("finding", "f1");
        assert_eq!(listed(&*store, &narrowed, 100).await, [run_a]);
        assert_eq!(listed(&*store, &ActorFilter::new().label("finding", "f2"), 100).await, [run_b]);
        assert!(listed(&*store, &ActorFilter::new().label("finding", "f3"), 100).await.is_empty());
        assert!(listed(&*store, &ActorFilter::prefix("nothing/").label("finding", "f1"), 100).await.is_empty());
        assert!(!listed(&*store, &f1, 100).await.contains(&plain), "an instance without labels is not listed");
    })
    .await;
}

/// label filter - an instance is listed only when it has every label of the filter with that value
pub async fn label_filter_every_label_must_match<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let both = labelled(t, &TYPE, "both", &[("repo", "monorepo"), ("finding", "f1"), ("kind", "run")]).await;
        labelled(t, &TYPE, "repo", &[("repo", "monorepo")]).await;
        labelled(t, &TYPE, "other-value", &[("repo", "monorepo"), ("finding", "f2")]).await;
        labelled(t, &TYPE, "finding", &[("finding", "f1")]).await;
        let store = t.store();

        let filter = ActorFilter::new().label("repo", "monorepo").label("finding", "f1");
        assert_eq!(listed(&*store, &filter, 100).await, [both]);
        assert_eq!(listed(&*store, &ActorFilter::new().label("repo", "monorepo"), 100).await.len(), 3);
        let missing = ActorFilter::new().label("repo", "monorepo").label("absent", "x");
        assert!(listed(&*store, &missing, 100).await.is_empty(), "a label no instance has");
    })
    .await;
}

/// label filter - five matching instances among others, listed two at a time, take three pages, each `next` the last
/// address of its page and the last page without one
pub async fn label_filter_pages_keep_their_order_cursors_and_limit<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let mut matching = Vec::new();
        for i in 0..5 {
            matching.push(labelled(t, &TYPE, &format!("m{i}"), &[("repo", "monorepo")]).await);
            // Others between them, in the same prefix range.
            labelled(t, &TYPE, &format!("m{i}x"), &[("repo", "other")]).await;
        }
        let store = t.store();
        let filter = ActorFilter::new().label("repo", "monorepo");

        let first = store.list(&filter, None, 2).await.unwrap();
        assert_eq!(first.items, matching[..2]);
        assert_eq!(first.next, Some(PageCursor(matching[1].to_string())), "the last address of its page");
        let second = store.list(&filter, first.next.as_ref(), 2).await.unwrap();
        assert_eq!(second.items, matching[2..4]);
        assert_eq!(second.next, Some(PageCursor(matching[3].to_string())));
        let third = store.list(&filter, second.next.as_ref(), 2).await.unwrap();
        assert_eq!(third.items, matching[4..]);
        assert_eq!(third.next, None, "the last page");
        assert_eq!(listed(&*store, &filter, 2).await, matching);
        assert_eq!(listed(&*store, &filter, 1).await, matching);
    })
    .await;
}

/// label filter - a value may hold `=` and a name may hold dots, dashes and underscores; each matches only itself
pub async fn label_filter_matches_values_with_equals_and_names_with_dots<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let expr = labelled(t, &TYPE, "expr", &[("expr", "a=b"), ("cicada.io_kind-x", "v.1")]).await;
        labelled(t, &TYPE, "plain", &[("expr", "a"), ("cicada", "v.1")]).await;
        let store = t.store();

        assert_eq!(
            listed(&*store, &ActorFilter::new().label("cicada.io_kind-x", "v.1"), 100).await,
            std::slice::from_ref(&expr)
        );
        assert_eq!(listed(&*store, &ActorFilter::new().label("expr", "a=b"), 100).await, [expr]);
        assert!(listed(&*store, &ActorFilter::new().label("expr", "a=b=c"), 100).await.is_empty());
        assert!(listed(&*store, &ActorFilter::new().label("cicada.io", "v.1"), 100).await.is_empty());
    })
    .await;
}

/// label filter - a filter without labels lists every instance under its prefix, labelled or not, as before
pub async fn label_filter_without_labels_lists_as_before<B: FixtureFactory>(backend: &B) {
    store_test(backend, async |t| {
        let labelled_a = labelled(t, &TYPE, "a", &[("repo", "monorepo")]).await;
        let other = labelled(t, &OTHER, "a", &[]).await;
        let plain = t.new_actor_named(&TYPE, "b", json!({})).await;
        let store = t.store();

        assert_eq!(listed(&*store, &ActorFilter::new(), 100).await, [labelled_a.clone(), plain.clone(), other]);
        assert_eq!(listed(&*store, &format!("{}/", TYPE.as_str()).into(), 1).await, [labelled_a, plain]);
    })
    .await;
}
