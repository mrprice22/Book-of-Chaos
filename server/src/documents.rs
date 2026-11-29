//! What a work's documents say at a given step of its timeline (M18.2).
//!
//! A document is stored on the node where it changes (M18.1). Its value at node N is
//! the latest one along N's ancestor path: N itself, then N's parent, and so on to the
//! root. Nothing on a sibling branch, and nothing written after N on N's own line,
//! is on that path, which is what makes a fork see the story as it stood where it
//! forked, and a rewind scrubber (M20.5) show an earlier step truthfully.
//!
//! Like `unlock.rs`, nothing here touches SpacetimeDB. A caller gathers a work's nodes
//! and documents as plain data and calls in. Bodies never enter: the core never parses
//! one, so a document is named by its id and the caller looks the body up.

use std::collections::{BTreeMap, HashMap, HashSet};

/// A node, reduced to its place in the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimelineNode {
    pub node_id: String,
    /// None only for a work's first node.
    pub parent: Option<String>,
}

/// A document, reduced to where it was written and what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentRef {
    pub document_id: u64,
    pub node_id: String,
    pub schema_id: String,
}

/// A snapshot of one work's timeline tree.
#[derive(Clone, Debug, Default)]
pub struct Timeline {
    parent_of: HashMap<String, Option<String>>,
}

impl Timeline {
    pub fn new(nodes: impl IntoIterator<Item = TimelineNode>) -> Self {
        Self {
            parent_of: nodes.into_iter().map(|n| (n.node_id, n.parent)).collect(),
        }
    }

    /// `node_id`, then its parent, and so on to the root. Empty for a node the
    /// snapshot does not hold. The path stops at a parent the snapshot does not
    /// hold, and at a node it has already visited, so a damaged snapshot cannot loop.
    pub fn ancestor_path(&self, node_id: &str) -> Vec<&str> {
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let mut next = self
            .parent_of
            .get_key_value(node_id)
            .map(|(id, _)| id.as_str());
        while let Some(id) = next {
            if !seen.insert(id) {
                break;
            }
            path.push(id);
            next = self
                .parent_of
                .get(id)
                .and_then(|parent| parent.as_deref())
                .and_then(|parent| self.parent_of.get_key_value(parent))
                .map(|(id, _)| id.as_str());
        }
        path
    }
}

/// The value of one schema's document at `node_id`: the document on the nearest node
/// of its ancestor path that has one. None if no node on the path has one, or the
/// node is not in the timeline.
pub fn document_at<'a>(
    timeline: &Timeline,
    documents: &'a [DocumentRef],
    node_id: &str,
    schema_id: &str,
) -> Option<&'a DocumentRef> {
    documents_at(timeline, documents, node_id).remove(schema_id)
}

/// Every schema's document at `node_id`, keyed by schema id: for each, the document on
/// the nearest node of the ancestor path that has one.
///
/// M18.1 allows one document per node and schema id. Should a snapshot hold two, the
/// later written (the higher id) wins, so the answer never depends on input order.
pub fn documents_at<'a>(
    timeline: &Timeline,
    documents: &'a [DocumentRef],
    node_id: &str,
) -> BTreeMap<&'a str, &'a DocumentRef> {
    let mut on_node: HashMap<&str, Vec<&'a DocumentRef>> = HashMap::new();
    for doc in documents {
        on_node.entry(doc.node_id.as_str()).or_default().push(doc);
    }
    let mut found: BTreeMap<&'a str, &'a DocumentRef> = BTreeMap::new();
    for id in timeline.ancestor_path(node_id) {
        let mut here: BTreeMap<&'a str, &'a DocumentRef> = BTreeMap::new();
        for doc in on_node.get(id).into_iter().flatten() {
            let slot = here.entry(doc.schema_id.as_str()).or_insert(doc);
            if doc.document_id > slot.document_id {
                *slot = doc;
            }
        }
        for (schema_id, doc) in here {
            // Nearer nodes were visited first, so a schema already found stays.
            found.entry(schema_id).or_insert(doc);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, parent: Option<&str>) -> TimelineNode {
        TimelineNode {
            node_id: id.to_string(),
            parent: parent.map(str::to_string),
        }
    }

    fn doc(document_id: u64, node_id: &str, schema_id: &str) -> DocumentRef {
        DocumentRef {
            document_id,
            node_id: node_id.to_string(),
            schema_id: schema_id.to_string(),
        }
    }

    /// A trunk a → b → c → d, and a fork f whose parent is b (a sibling of c), with g
    /// after it on the fork.
    ///
    /// ```text
    ///   a ── b ── c ── d        trunk
    ///         └── f ── g        fork of c
    /// ```
    fn tree() -> Timeline {
        Timeline::new([
            node("a", None),
            node("b", Some("a")),
            node("c", Some("b")),
            node("d", Some("c")),
            node("f", Some("b")),
            node("g", Some("f")),
        ])
    }

    fn docs() -> Vec<DocumentRef> {
        vec![
            doc(1, "a", "sheet"),
            doc(2, "a", "scene"),
            doc(3, "c", "sheet"),
            doc(4, "d", "scene"),
            doc(5, "f", "sheet"),
        ]
    }

    #[test]
    fn the_ancestor_path_runs_from_the_node_to_the_root() {
        let t = tree();
        assert_eq!(t.ancestor_path("d"), ["d", "c", "b", "a"]);
        assert_eq!(t.ancestor_path("g"), ["g", "f", "b", "a"]);
        assert_eq!(t.ancestor_path("a"), ["a"]);
        assert!(t.ancestor_path("nope").is_empty());
    }

    #[test]
    fn a_damaged_snapshot_cannot_loop_or_wander() {
        let looped = Timeline::new([node("x", Some("y")), node("y", Some("x"))]);
        assert_eq!(looped.ancestor_path("x"), ["x", "y"]);
        let orphan = Timeline::new([node("x", Some("gone"))]);
        assert_eq!(orphan.ancestor_path("x"), ["x"]);
    }

    #[test]
    fn a_documents_value_is_the_latest_along_the_ancestor_path() {
        let (t, docs) = (tree(), docs());
        let id =
            |node: &str, schema: &str| document_at(&t, &docs, node, schema).map(|d| d.document_id);
        // (node, schema) -> the document in force there
        let cases = [
            (("a", "sheet"), Some(1), "written on the node itself"),
            (("b", "sheet"), Some(1), "inherited from the parent"),
            (
                ("c", "sheet"),
                Some(3),
                "a change replaces what came before",
            ),
            (("d", "sheet"), Some(3), "and is inherited in turn"),
            (("c", "scene"), Some(2), "schemas change independently"),
            (("d", "scene"), Some(4), "the other schema's own change"),
            (("f", "sheet"), Some(5), "a fork's own change"),
            (
                ("g", "scene"),
                Some(2),
                "a fork sees the trunk as it stood where it forked",
            ),
            (("b", "map"), None, "a schema no node on the path has"),
            (("nope", "sheet"), None, "a node the timeline does not hold"),
        ];
        for ((node, schema), want, what) in cases {
            assert_eq!(id(node, schema), want, "{what}");
        }
    }

    #[test]
    fn a_sibling_or_a_later_step_never_leaks_into_a_node() {
        let (t, docs) = (tree(), docs());
        // b comes before both c (trunk) and f (fork): neither's change is at b.
        assert_eq!(
            document_at(&t, &docs, "b", "sheet").map(|d| d.document_id),
            Some(1)
        );
        // g is on the fork: the trunk's later changes at c and d are not on its path.
        let at_g: Vec<u64> = documents_at(&t, &docs, "g")
            .values()
            .map(|d| d.document_id)
            .collect();
        assert_eq!(at_g, [2, 5], "scene from a, sheet from f");
    }

    #[test]
    fn every_schema_at_a_node_comes_back_keyed_by_schema_id() {
        let (t, docs) = (tree(), docs());
        let at_d: Vec<(&str, u64)> = documents_at(&t, &docs, "d")
            .into_iter()
            .map(|(schema, d)| (schema, d.document_id))
            .collect();
        assert_eq!(at_d, [("scene", 4), ("sheet", 3)]);
        assert!(documents_at(&t, &docs, "nope").is_empty());
        assert!(documents_at(&t, &[], "d").is_empty());
    }

    #[test]
    fn the_answer_does_not_depend_on_input_order() {
        let t = tree();
        let mut forward = docs();
        forward.push(doc(9, "c", "sheet")); // a second copy M18.1 would refuse
        let mut backward = forward.clone();
        backward.reverse();
        for docs in [&forward, &backward] {
            assert_eq!(
                document_at(&t, docs, "d", "sheet").map(|d| d.document_id),
                Some(9),
                "the later written wins"
            );
        }
    }
}
