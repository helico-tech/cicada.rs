//! `get tree`: an actor and every actor under it. The tree is read first, over the children route and one actor read
//! per child, and printed after, so the order of reading is free and the output bounded by `--max`.

use std::collections::BTreeMap;
use std::io::Write;

use anyhow::bail;
use cicada::ActorAddress;
use cicada_axum::MAX_PAGE_SIZE;
use cicada_client::ActorClient;
use futures::{StreamExt, TryStreamExt, stream};
use serde::Serialize;

use crate::output::{Format, escaped, structured};

/// How many actor reads run at once.
const READS: usize = 8;
/// The most parents `--root` follows up.
const MAX_UP: usize = 64;

/// One actor read.
#[derive(Debug)]
struct Entry {
    address: ActorAddress,
    /// Its labels; `None` when it was gone by the time it was read.
    labels: Option<BTreeMap<String, String>>,
    /// Indexes of its children read, in the order read.
    children: Vec<usize>,
    /// The actor named on the command line, under `--root`.
    given: bool,
}

/// A tree as read: the top actor at index 0.
#[derive(Debug)]
pub(crate) struct Tree {
    entries: Vec<Entry>,
    /// The walk stopped at `max` actors while more were left to read.
    stopped: bool,
    max: usize,
}

impl Tree {
    /// Reads the tree of `actor`, at most `max` actors (at least 1); with `root`, from the top of the parents above it.
    /// An absent `actor` is the error "actor … not found".
    pub(crate) async fn read(
        client: &ActorClient,
        actor: &ActorAddress,
        max: usize,
        root: bool,
    ) -> anyhow::Result<Self> {
        let max = max.max(1);
        let Some(view) = client.get_actor(actor).await? else { bail!("actor {actor} not found") };
        // The given actor, then its parents up: address, labels, parent.
        let mut path = vec![(view.address, view.labels, view.parent)];
        while root && let Some(parent) = path.last().and_then(|(_, _, parent)| parent.clone()) {
            if path.len() > MAX_UP {
                bail!("actor {actor} has more than {MAX_UP} parents above it; print its tree without --root");
            }
            // A parent gone on the way: the tree starts at the highest actor read.
            let Some(view) = client.get_actor(&parent).await? else { break };
            path.push((view.address, view.labels, view.parent));
        }
        let given = path.len() - 1;
        let mut tree = Self { entries: Vec::new(), stopped: path.len() > max, max };
        for (i, (address, labels, _)) in path.into_iter().rev().take(max).enumerate() {
            if i > 0 {
                tree.entries[i - 1].children.push(i);
            }
            tree.entries.push(Entry { address, labels: Some(labels), children: Vec::new(), given: root && i == given });
        }
        if tree.stopped {
            return Ok(tree);
        }
        // Depth first. Each actor of the path is taken before its siblings, the given one first: its parent's other
        // children are read only after its own branch, so `--max` cannot hide it.
        let last = tree.entries.len() - 1;
        let mut stack: Vec<(usize, Option<ActorAddress>)> =
            (0..=last).map(|i| (i, (i < last).then(|| tree.entries[i + 1].address.clone()))).collect();
        while let Some((node, skip)) = stack.pop() {
            let found = tree.children(client, node, skip.as_ref()).await?;
            let views: Vec<_> = stream::iter(found)
                .map(|address| async move { client.get_actor(&address).await.map(|view| (address, view)) })
                .buffered(READS)
                .try_collect()
                .await?;
            let first = tree.entries.len();
            for (address, view) in views {
                let index = tree.entries.len();
                tree.entries[node].children.push(index);
                let labels = view.map(|v| v.labels);
                tree.entries.push(Entry { address, labels, children: Vec::new(), given: false });
            }
            if tree.stopped {
                break;
            }
            let read = (first..tree.entries.len()).rev().filter(|&i| tree.entries[i].labels.is_some());
            stack.extend(read.map(|i| (i, None)));
        }
        Ok(tree)
    }

    /// The children of `node` not yet read, skipping `skip` (read already), in address order: each page asks for at
    /// most what `max` still allows, plus one while `skip` is unseen, and reading sets `stopped` and ends when a child
    /// is left over. With nothing left, pages of one child say whether the walk stops: the first that is not `skip`, or
    /// a next page after `skip`, stops it.
    async fn children(
        &mut self,
        client: &ActorClient,
        node: usize,
        skip: Option<&ActorAddress>,
    ) -> anyhow::Result<Vec<ActorAddress>> {
        let address = self.entries[node].address.clone();
        let mut found = Vec::new();
        let mut unseen = skip.is_some();
        let mut cursor: Option<String> = None;
        loop {
            let left = self.max - self.entries.len() - found.len();
            let limit = (left + usize::from(unseen)).clamp(1, MAX_PAGE_SIZE);
            // A parent gone since it was read has no children left.
            let Some(page) = client.children(&address, cursor.as_deref(), Some(limit)).await? else { break };
            for child in page.items {
                if Some(&child) == skip {
                    unseen = false;
                } else if self.entries.len() + found.len() == self.max {
                    self.stopped = true;
                    return Ok(found);
                } else {
                    found.push(child);
                }
            }
            match page.next {
                None => break,
                Some(_) if self.entries.len() + found.len() == self.max && !unseen => {
                    self.stopped = true;
                    break;
                }
                next => cursor = next,
            }
        }
        Ok(found)
    }

    /// Writes the tree in `format`: lines with branches for a table, one nested object for JSON and YAML.
    pub(crate) fn write(&self, out: &mut (dyn Write + Send), format: Format) -> anyhow::Result<()> {
        match format {
            Format::Table | Format::Wide => {
                let mut lines = Vec::new();
                self.lines(0, None, "", None, &mut lines);
                let width = lines.iter().map(|(head, _)| head.chars().count()).max().unwrap_or(0);
                for (head, labels) in lines {
                    writeln!(out, "{}", escaped(format!("{head:<width$}  {labels}").trim_end()))?;
                }
                if self.stopped {
                    let actors = if self.max == 1 { "actor" } else { "actors" };
                    writeln!(out, "… stopped at {} {actors}; raise --max", self.max)?;
                }
                Ok(())
            }
            Format::Json | Format::Yaml => {
                let mut top = self.node(0);
                top.stopped = self.stopped;
                structured(out, format, &top)
            }
        }
    }

    /// The lines of `index` and everything under it: the branch and address, and the labels that differ from
    /// `parent`'s (all of them on the top line). `last` is whether it is its parent's last child, `None` on top.
    fn lines(
        &self,
        index: usize,
        parent: Option<&BTreeMap<String, String>>,
        prefix: &str,
        last: Option<bool>,
        lines: &mut Vec<(String, String)>,
    ) {
        let entry = &self.entries[index];
        let (branch, below) = match last {
            None => ("", String::new()),
            Some(true) => ("└─ ", format!("{prefix}   ")),
            Some(false) => ("├─ ", format!("{prefix}│  ")),
        };
        let mark = match (&entry.labels, entry.given) {
            (None, _) => " (gone)",
            (Some(_), true) => " ◀",
            (Some(_), false) => "",
        };
        let empty = BTreeMap::new();
        let labels = entry.labels.as_ref().unwrap_or(&empty);
        let own: Vec<String> = labels
            .iter()
            .filter(|&(name, value)| parent.and_then(|p| p.get(name)) != Some(value))
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        lines.push((format!("{prefix}{branch}{}{mark}", entry.address), own.join(" ")));
        let children = self.sorted(index);
        for (i, &child) in children.iter().enumerate() {
            self.lines(child, Some(labels), &below, Some(i + 1 == children.len()), lines);
        }
    }

    /// The children of `index` in address order: the order of the children route, with an actor of `--root`'s path
    /// in its place.
    fn sorted(&self, index: usize) -> Vec<usize> {
        let mut children = self.entries[index].children.clone();
        children.sort_by(|&a, &b| self.entries[a].address.as_str().cmp(self.entries[b].address.as_str()));
        children
    }

    fn node(&self, index: usize) -> Node<'_> {
        let entry = &self.entries[index];
        Node {
            address: &entry.address,
            labels: entry.labels.clone().unwrap_or_default(),
            gone: entry.labels.is_none(),
            given: entry.given,
            stopped: false,
            children: self.sorted(index).into_iter().map(|child| self.node(child)).collect(),
        }
    }
}

/// One actor of the tree in JSON and YAML.
#[derive(Serialize)]
struct Node<'a> {
    address: &'a ActorAddress,
    labels: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "is_false")]
    gone: bool,
    #[serde(skip_serializing_if = "is_false")]
    given: bool,
    #[serde(skip_serializing_if = "is_false")]
    stopped: bool,
    children: Vec<Node<'a>>,
}

fn is_false(value: &bool) -> bool {
    !value
}
