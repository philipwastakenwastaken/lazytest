//! Test namespace tree with status tracking and TUI navigation helpers.
//!
//! A [`TestNode`] is either a `Namespace` (with named children) or a `Test`
//! leaf (with a [`TestStatus`]). The tree is built from fully-qualified
//! dotnet test names and can be compressed to merge single-child namespaces.

use std::collections::{BTreeMap, HashSet};

use super::test_status::TestStatus;

/// A flattened row produced by [`TestNode::flatten_visible`], suitable for
/// rendering in a list-style TUI widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatNode {
    /// Nesting depth (0 for root children).
    pub depth: usize,
    /// Display name of this node (the last segment, not the full FQN).
    pub name: String,
    /// Fully-qualified name built by joining ancestor segments with `.`.
    pub fqn: String,
    /// `true` if this is a test leaf, `false` if namespace.
    pub is_leaf: bool,
    /// `true` if this namespace is currently expanded (always `false` for leaves).
    pub is_expanded: bool,
    /// Aggregated status (leaf status for tests, worst-child for namespaces).
    pub status: TestStatus,
}

/// Namespace → … → Test leaf
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestNode {
    /// An interior node mapping child names to sub-trees.
    Namespace(BTreeMap<String, TestNode>),
    /// A test method leaf with its execution status.
    Test(TestStatus),
}

impl TestNode {
    fn namespace() -> Self {
        TestNode::Namespace(BTreeMap::new())
    }

    /// Build a tree from a list of fully-qualified test names.
    ///
    /// Each name is split on `.` (respecting parenthesized parameters) to
    /// form the namespace hierarchy. All leaves start as [`TestStatus::NotRun`].
    pub fn new(fully_qualified_test_names: &[String]) -> Self {
        let mut tree = TestNode::namespace();
        for t in fully_qualified_test_names {
            tree.insert(t);
        }
        tree
    }

    /// Insert a fully-qualified test name into the tree.
    ///
    /// Splits on `.` before any `(` to separate namespace segments from
    /// parameterized suffixes.
    pub fn insert(&mut self, fqn: &str) {
        match self {
            TestNode::Namespace(children) => {
                let param_start = fqn.find('(').unwrap_or(fqn.len());

                if let Some(dot_pos) = fqn[..param_start].find('.') {
                    let head = &fqn[..dot_pos];
                    let tail = &fqn[dot_pos + 1..];

                    children
                        .entry(head.to_owned())
                        .or_insert_with(TestNode::namespace)
                        .insert(tail);
                } else {
                    children.insert(fqn.to_owned(), TestNode::Test(TestStatus::NotRun));
                }
            }
            TestNode::Test(_) => unreachable!("cannot insert under Test leaf"),
        }
    }

    /// Compress single-child namespace chains into merged keys.
    ///
    /// For example, `A → B → C → [tests]` becomes `A.B.C → [tests]`
    /// when `A` and `B` each have exactly one child.
    pub fn compress(self) -> Self {
        match self {
            TestNode::Test(s) => TestNode::Test(s),

            TestNode::Namespace(children) => {
                let mut new_children = BTreeMap::new();
                for (key, child) in children {
                    let child = child.compress();

                    if let TestNode::Namespace(grand) = child {
                        if grand.len() == 1 {
                            let (gkey, gnode) = grand.into_iter().next().unwrap();
                            let merged_key = format!("{key}.{gkey}");
                            new_children.insert(merged_key, gnode);
                            continue;
                        } else {
                            new_children.insert(key, TestNode::Namespace(grand));
                            continue;
                        }
                    }

                    new_children.insert(key, child);
                }
                TestNode::Namespace(new_children)
            }
        }
    }

    /// Flatten the tree into a list of visible rows for the TUI.
    ///
    /// Only children of expanded namespaces are included. `expanded` contains
    /// the FQNs of currently-expanded namespace nodes.
    pub fn flatten_visible(&self, expanded: &HashSet<String>) -> Vec<FlatNode> {
        let mut result = Vec::new();
        if let TestNode::Namespace(children) = self {
            for (name, child) in children {
                Self::flatten_recursive(child, name, name, 0, expanded, &mut result);
            }
        }
        result
    }

    /// Flatten leaves matching a predicate together with the ancestor
    /// namespaces needed to show them in context.
    pub fn flatten_matching_visible<F>(&self, predicate: F) -> Vec<FlatNode>
    where
        F: Fn(&str, &TestNode) -> bool,
    {
        let mut result = Vec::new();
        if let TestNode::Namespace(children) = self {
            for (name, child) in children {
                Self::flatten_matching_recursive(child, name, name, 0, &predicate, &mut result);
            }
        }
        result
    }

    /// Flatten only tests whose full FQN matches `filter`, along with the
    /// ancestor namespaces needed to show those matches in context.
    pub fn flatten_filtered_visible(&self, filter: &str) -> Vec<FlatNode> {
        let normalized_filter = filter.trim().to_lowercase();
        if normalized_filter.is_empty() {
            return self.flatten_visible(&HashSet::new());
        }

        self.flatten_matching_visible(|fqn, _node| fqn.to_lowercase().contains(&normalized_filter))
    }

    fn flatten_recursive(
        node: &TestNode,
        name: &str,
        fqn: &str,
        depth: usize,
        expanded: &HashSet<String>,
        out: &mut Vec<FlatNode>,
    ) {
        match node {
            TestNode::Test(status) => {
                out.push(FlatNode {
                    depth,
                    name: name.to_owned(),
                    fqn: fqn.to_owned(),
                    is_leaf: true,
                    is_expanded: false,
                    status: *status,
                });
            }
            TestNode::Namespace(children) => {
                let is_expanded = expanded.contains(fqn);
                let status = node.aggregate_status();
                out.push(FlatNode {
                    depth,
                    name: name.to_owned(),
                    fqn: fqn.to_owned(),
                    is_leaf: false,
                    is_expanded,
                    status,
                });

                if is_expanded {
                    for (child_name, child_node) in children {
                        let child_fqn = format!("{fqn}.{child_name}");
                        Self::flatten_recursive(
                            child_node,
                            child_name,
                            &child_fqn,
                            depth + 1,
                            expanded,
                            out,
                        );
                    }
                }
            }
        }
    }

    fn flatten_matching_recursive<F>(
        node: &TestNode,
        name: &str,
        fqn: &str,
        depth: usize,
        predicate: &F,
        out: &mut Vec<FlatNode>,
    ) -> bool
    where
        F: Fn(&str, &TestNode) -> bool,
    {
        match node {
            TestNode::Test(status) => {
                if predicate(fqn, node) {
                    out.push(FlatNode {
                        depth,
                        name: name.to_owned(),
                        fqn: fqn.to_owned(),
                        is_leaf: true,
                        is_expanded: false,
                        status: *status,
                    });
                    true
                } else {
                    false
                }
            }
            TestNode::Namespace(children) => {
                let mut child_rows = Vec::new();
                let mut has_match = false;

                for (child_name, child_node) in children {
                    let child_fqn = format!("{fqn}.{child_name}");
                    has_match |= Self::flatten_matching_recursive(
                        child_node,
                        child_name,
                        &child_fqn,
                        depth + 1,
                        predicate,
                        &mut child_rows,
                    );
                }

                if has_match {
                    out.push(FlatNode {
                        depth,
                        name: name.to_owned(),
                        fqn: fqn.to_owned(),
                        is_leaf: false,
                        is_expanded: true,
                        status: node.aggregate_status(),
                    });
                    out.extend(child_rows);
                }

                has_match
            }
        }
    }

    /// Collect all leaf test FQNs under this node.
    ///
    /// `prefix` is the FQN prefix leading to this node.
    pub fn get_all_test_fqns(&self, prefix: &str) -> Vec<String> {
        let mut result = Vec::new();
        self.collect_fqns(prefix, &mut result);
        result
    }

    fn collect_fqns(&self, prefix: &str, out: &mut Vec<String>) {
        match self {
            TestNode::Test(_) => {
                out.push(prefix.to_owned());
            }
            TestNode::Namespace(children) => {
                for (name, child) in children {
                    let child_fqn = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix}.{name}")
                    };
                    child.collect_fqns(&child_fqn, out);
                }
            }
        }
    }

    fn child_tail<'a>(child_key: &str, fqn: &'a str) -> Option<Option<&'a str>> {
        if fqn == child_key {
            Some(None)
        } else {
            fqn.strip_prefix(child_key).and_then(|rest| {
                if rest.starts_with('.') {
                    Some(Some(&rest[1..]))
                } else if rest.starts_with('(') {
                    // Parameterized variant of the same test leaf
                    Some(None)
                } else {
                    None
                }
            })
        }
    }

    fn matching_child_key<'a>(
        children: impl Iterator<Item = &'a String>,
        fqn: &str,
    ) -> Option<&'a str> {
        children
            .filter(|key| Self::child_tail(key, fqn).is_some())
            .max_by_key(|key| key.len())
            .map(String::as_str)
    }

    /// Priority for merging parameterized variant results.
    ///
    /// Running/NotRun < Passed < Failed — so a single failure keeps the leaf as Failed.
    fn result_priority(s: TestStatus) -> u8 {
        match s {
            TestStatus::Running | TestStatus::NotRun => 0,
            TestStatus::Passed => 1,
            TestStatus::Failed => 2,
        }
    }

    /// Update the status of a leaf test identified by its FQN.
    ///
    /// Returns `true` if the test was found and updated, `false` otherwise.
    pub fn set_status(&mut self, fqn: &str, status: TestStatus) -> bool {
        match self {
            TestNode::Test(s) => {
                // We're at a leaf — if fqn is empty-ish this is the target
                // (but normally set_status is called on the root with full fqn)
                if fqn.is_empty() {
                    *s = status;
                    return true;
                }
                false
            }
            TestNode::Namespace(children) => {
                let Some(child_key) =
                    Self::matching_child_key(children.keys(), fqn).map(str::to_owned)
                else {
                    return false;
                };

                match Self::child_tail(&child_key, fqn).expect("matched child key must split") {
                    Some(tail) => children
                        .get_mut(&child_key)
                        .is_some_and(|child| child.set_status(tail, status)),
                    None => {
                        if let Some(TestNode::Test(s)) = children.get_mut(&child_key) {
                            let is_parameterized = fqn != child_key.as_str();
                            if is_parameterized {
                                // Multiple parameterized variants map to the same leaf.
                                // Only escalate: Running → Passed/Failed, Passed → Failed.
                                if Self::result_priority(status) >= Self::result_priority(*s) {
                                    *s = status;
                                }
                            } else {
                                *s = status;
                            }
                            true
                        } else {
                            false
                        }
                    }
                }
            }
        }
    }

    /// Compute the aggregate status of this node.
    ///
    /// For leaves, returns the leaf status. For namespaces, returns the
    /// "worst" status among all descendants.
    pub fn aggregate_status(&self) -> TestStatus {
        match self {
            TestNode::Test(s) => *s,
            TestNode::Namespace(children) => {
                TestStatus::aggregate(children.values().map(|c| c.aggregate_status()))
            }
        }
    }

    /// Look up the node at `fqn` and return a reference to it.
    pub fn find(&self, fqn: &str) -> Option<&TestNode> {
        if fqn.is_empty() {
            return Some(self);
        }
        match self {
            TestNode::Test(_) => None,
            TestNode::Namespace(children) => {
                let child_key = Self::matching_child_key(children.keys(), fqn)?;
                let child = children.get(child_key)?;
                match Self::child_tail(child_key, fqn).expect("matched child key must split") {
                    Some(tail) => child.find(tail),
                    None => Some(child),
                }
            }
        }
    }

    /// Pretty-print for demo/debugging.
    pub fn print(&self, depth: usize) {
        match self {
            TestNode::Namespace(children) => {
                let indent = "  ".repeat(depth);
                for (key, value) in children {
                    match value {
                        TestNode::Namespace(_) => {
                            println!("{indent}{key}");
                            value.print(depth + 1);
                        }
                        TestNode::Test(status) => {
                            println!("{indent}{status} {key}");
                        }
                    }
                }
            }
            TestNode::Test(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> TestNode {
        let names = vec![
            "A.B.Test1".to_string(),
            "A.B.Test2".to_string(),
            "A.C.Test3".to_string(),
            "D.Test4".to_string(),
        ];
        TestNode::new(&names)
    }

    #[test]
    fn new_builds_correct_structure() {
        let tree = sample_tree();
        // Root should be a namespace with 2 children: A and D
        if let TestNode::Namespace(children) = &tree {
            assert_eq!(children.len(), 2);
            assert!(children.contains_key("A"));
            assert!(children.contains_key("D"));
        } else {
            panic!("root should be Namespace");
        }
    }

    #[test]
    fn insert_creates_leaves() {
        let tree = sample_tree();
        assert!(matches!(tree.find("A.B.Test1"), Some(TestNode::Test(_))));
        assert!(matches!(tree.find("D.Test4"), Some(TestNode::Test(_))));
    }

    #[test]
    fn leaves_start_as_not_run() {
        let tree = sample_tree();
        if let Some(TestNode::Test(s)) = tree.find("A.B.Test1") {
            assert_eq!(*s, TestStatus::NotRun);
        } else {
            panic!("expected Test leaf");
        }
    }

    #[test]
    fn compress_merges_single_child() {
        let names = vec!["A.B.C.Test1".to_string()];
        let tree = TestNode::new(&names).compress();
        // Entire single-child chain merges: A→B→C→Test1 becomes "A.B.C.Test1"
        if let TestNode::Namespace(children) = &tree {
            assert!(children.contains_key("A.B.C.Test1"));
            assert!(matches!(
                children.get("A.B.C.Test1"),
                Some(TestNode::Test(_))
            ));
        } else {
            panic!("root should be Namespace");
        }
    }

    #[test]
    fn find_handles_compressed_full_paths() {
        let names = vec!["A.C.Test3".to_string(), "D.Test4".to_string()];
        let tree = TestNode::new(&names).compress();

        assert!(matches!(tree.find("A.C.Test3"), Some(TestNode::Test(_))));
        assert!(matches!(tree.find("D.Test4"), Some(TestNode::Test(_))));
    }

    #[test]
    fn set_status_handles_compressed_full_paths() {
        let names = vec!["A.C.Test3".to_string(), "D.Test4".to_string()];
        let mut tree = TestNode::new(&names).compress();

        assert!(tree.set_status("A.C.Test3", TestStatus::Passed));
        assert!(tree.set_status("D.Test4", TestStatus::Failed));
        assert_eq!(
            tree.find("A.C.Test3").unwrap().aggregate_status(),
            TestStatus::Passed
        );
        assert_eq!(
            tree.find("D.Test4").unwrap().aggregate_status(),
            TestStatus::Failed
        );
    }

    #[test]
    fn flatten_visible_collapsed() {
        let tree = sample_tree();
        let expanded = HashSet::new();
        let flat = tree.flatten_visible(&expanded);
        // Only top-level: A and D
        assert_eq!(flat.len(), 2);
        assert_eq!(flat[0].name, "A");
        assert!(!flat[0].is_expanded);
        assert_eq!(flat[1].name, "D");
    }

    #[test]
    fn flatten_visible_expanded() {
        let tree = sample_tree();
        let mut expanded = HashSet::new();
        expanded.insert("A".to_string());
        let flat = tree.flatten_visible(&expanded);
        // A (expanded), B, C, D
        assert_eq!(flat.len(), 4);
        assert_eq!(flat[0].name, "A");
        assert!(flat[0].is_expanded);
        assert_eq!(flat[1].name, "B");
        assert_eq!(flat[1].depth, 1);
        assert_eq!(flat[2].name, "C");
        assert_eq!(flat[2].depth, 1);
        assert_eq!(flat[3].name, "D");
    }

    #[test]
    fn flatten_visible_deeply_expanded() {
        let tree = sample_tree();
        let mut expanded = HashSet::new();
        expanded.insert("A".to_string());
        expanded.insert("A.B".to_string());
        let flat = tree.flatten_visible(&expanded);
        // A, B (expanded), Test1, Test2, C, D = 6 items
        assert_eq!(flat.len(), 6);
        assert_eq!(flat[2].name, "Test1");
        assert!(flat[2].is_leaf);
        assert_eq!(flat[2].fqn, "A.B.Test1");
    }

    #[test]
    fn flatten_filtered_visible_keeps_matching_ancestors() {
        let tree = sample_tree();

        let flat = tree.flatten_filtered_visible("Test1");

        assert_eq!(
            flat.iter()
                .map(|node| node.fqn.as_str())
                .collect::<Vec<_>>(),
            vec!["A", "A.B", "A.B.Test1"]
        );
        assert!(flat[0].is_expanded);
        assert!(flat[1].is_expanded);
        assert!(flat[2].is_leaf);
    }

    #[test]
    fn flatten_filtered_visible_is_case_insensitive() {
        let tree = sample_tree();

        let flat = tree.flatten_filtered_visible("a.c.test3");

        assert_eq!(
            flat.iter()
                .map(|node| node.fqn.as_str())
                .collect::<Vec<_>>(),
            vec!["A", "A.C", "A.C.Test3"]
        );
    }

    #[test]
    fn flatten_filtered_visible_handles_compressed_namespaces() {
        let names = vec![
            "Company.Project.Area.Test1".to_string(),
            "Company.Project.Other.Test2".to_string(),
        ];
        let tree = TestNode::new(&names).compress();

        let flat = tree.flatten_filtered_visible("area.test1");

        assert_eq!(
            flat.iter()
                .map(|node| node.fqn.as_str())
                .collect::<Vec<_>>(),
            vec!["Company.Project", "Company.Project.Area.Test1"]
        );
    }

    #[test]
    fn flatten_matching_visible_can_select_failed_leaves() {
        let mut tree = sample_tree();
        tree.set_status("A.B.Test2", TestStatus::Failed);
        tree.set_status("A.C.Test3", TestStatus::Passed);

        let flat = tree
            .flatten_matching_visible(|_fqn, node| node.aggregate_status() == TestStatus::Failed);

        assert_eq!(
            flat.iter()
                .map(|node| node.fqn.as_str())
                .collect::<Vec<_>>(),
            vec!["A", "A.B", "A.B.Test2"]
        );
    }

    #[test]
    fn get_all_test_fqns_from_root() {
        let tree = sample_tree();
        let mut fqns = tree.get_all_test_fqns("");
        fqns.sort();
        assert_eq!(fqns, vec!["A.B.Test1", "A.B.Test2", "A.C.Test3", "D.Test4"]);
    }

    #[test]
    fn get_all_test_fqns_from_subtree() {
        let tree = sample_tree();
        // Get the "A.B" subtree
        let ab = tree.find("A.B").unwrap();
        let fqns = ab.get_all_test_fqns("A.B");
        assert_eq!(fqns, vec!["A.B.Test1", "A.B.Test2"]);
    }

    #[test]
    fn set_status_updates_leaf() {
        let mut tree = sample_tree();
        assert!(tree.set_status("A.B.Test1", TestStatus::Passed));
        if let Some(TestNode::Test(s)) = tree.find("A.B.Test1") {
            assert_eq!(*s, TestStatus::Passed);
        } else {
            panic!("expected Test leaf");
        }
    }

    #[test]
    fn set_status_returns_false_for_missing() {
        let mut tree = sample_tree();
        assert!(!tree.set_status("X.Y.Z", TestStatus::Failed));
    }

    #[test]
    fn aggregate_status_all_not_run() {
        let tree = sample_tree();
        assert_eq!(tree.aggregate_status(), TestStatus::NotRun);
    }

    #[test]
    fn aggregate_status_mixed() {
        let mut tree = sample_tree();
        tree.set_status("A.B.Test1", TestStatus::Passed);
        tree.set_status("A.B.Test2", TestStatus::Failed);
        // The A.B namespace should be Failed (worst)
        assert_eq!(
            tree.find("A.B").unwrap().aggregate_status(),
            TestStatus::Failed
        );
        // Root should also be Failed
        assert_eq!(tree.aggregate_status(), TestStatus::Failed);
    }

    #[test]
    fn aggregate_status_all_passed() {
        let mut tree = sample_tree();
        tree.set_status("A.B.Test1", TestStatus::Passed);
        tree.set_status("A.B.Test2", TestStatus::Passed);
        tree.set_status("A.C.Test3", TestStatus::Passed);
        tree.set_status("D.Test4", TestStatus::Passed);
        assert_eq!(tree.aggregate_status(), TestStatus::Passed);
    }

    #[test]
    fn flatten_reflects_status() {
        let mut tree = sample_tree();
        tree.set_status("D.Test4", TestStatus::Passed);
        let mut expanded = HashSet::new();
        expanded.insert("D".to_string());
        let flat = tree.flatten_visible(&expanded);
        let d_test4 = flat.iter().find(|n| n.name == "Test4").unwrap();
        assert_eq!(d_test4.status, TestStatus::Passed);
    }

    #[test]
    fn parameterized_test_names() {
        let names = vec![
            "NS.Class.Method(param1)".to_string(),
            "NS.Class.Method(param2)".to_string(),
        ];
        let tree = TestNode::new(&names);
        let fqns = tree.get_all_test_fqns("");
        assert_eq!(fqns.len(), 2);
        assert!(fqns[0].contains("param1"));
        assert!(fqns[1].contains("param2"));
    }

    #[test]
    fn set_status_on_compressed_deep_chain() {
        let names = vec!["A.B.C.D.Test1".to_string(), "A.B.C.D.Test2".to_string()];
        let mut tree = TestNode::new(&names).compress();

        assert!(tree.set_status("A.B.C.D.Test1", TestStatus::Passed));
        assert!(tree.set_status("A.B.C.D.Test2", TestStatus::Failed));

        assert_eq!(
            tree.find("A.B.C.D.Test1").unwrap().aggregate_status(),
            TestStatus::Passed
        );
        assert_eq!(
            tree.find("A.B.C.D.Test2").unwrap().aggregate_status(),
            TestStatus::Failed
        );
        assert_eq!(
            tree.find("A.B.C.D").unwrap().aggregate_status(),
            TestStatus::Failed
        );
    }

    #[test]
    fn set_status_on_compressed_parameterized_tests() {
        let names = vec![
            "NS.Class.Method(1,2,3)".to_string(),
            "NS.Class.Method(4,5,6)".to_string(),
        ];
        let mut tree = TestNode::new(&names).compress();

        assert!(tree.set_status("NS.Class.Method(1,2,3)", TestStatus::Passed));
        assert!(tree.set_status("NS.Class.Method(4,5,6)", TestStatus::Passed));

        assert_eq!(tree.aggregate_status(), TestStatus::Passed);
    }

    #[test]
    fn set_status_compressed_multi_branch() {
        let names = vec![
            "Root.A.B.Test1".to_string(),
            "Root.A.B.Test2".to_string(),
            "Root.X.Y.Test3".to_string(),
        ];
        let mut tree = TestNode::new(&names).compress();

        tree.set_status("Root.A.B.Test1", TestStatus::Passed);
        tree.set_status("Root.A.B.Test2", TestStatus::Passed);
        tree.set_status("Root.X.Y.Test3", TestStatus::Running);

        assert_eq!(
            tree.find("Root.A.B").unwrap().aggregate_status(),
            TestStatus::Passed
        );
        assert_eq!(tree.aggregate_status(), TestStatus::Running);
    }

    #[test]
    fn set_status_parameterized_variant_matches_base_leaf() {
        // Discovery lists "Add_Parameterized" without params, but
        // dotnet test reports results with params appended.
        let names = vec!["NS.Class.Add_Parameterized".to_string()];
        let mut tree = TestNode::new(&names).compress();

        tree.set_status("NS.Class.Add_Parameterized", TestStatus::Running);
        assert!(tree.set_status(
            "NS.Class.Add_Parameterized(a: 0, b: 0, expected: 0)",
            TestStatus::Passed
        ));
        assert_eq!(
            tree.find("NS.Class.Add_Parameterized")
                .unwrap()
                .aggregate_status(),
            TestStatus::Passed
        );
    }

    #[test]
    fn set_status_parameterized_variant_escalates_to_failed() {
        let names = vec!["NS.Class.Method".to_string()];
        let mut tree = TestNode::new(&names).compress();

        tree.set_status("NS.Class.Method", TestStatus::Running);
        // First variant passes
        tree.set_status("NS.Class.Method(a: 1)", TestStatus::Passed);
        // Second variant fails
        tree.set_status("NS.Class.Method(a: 2)", TestStatus::Failed);
        // Third variant passes — should NOT override the failure
        tree.set_status("NS.Class.Method(a: 3)", TestStatus::Passed);

        assert_eq!(
            tree.find("NS.Class.Method").unwrap().aggregate_status(),
            TestStatus::Failed
        );
    }

    #[test]
    fn find_parameterized_variant_resolves_to_base_leaf() {
        let names = vec!["NS.Class.Method".to_string()];
        let tree = TestNode::new(&names).compress();

        let found = tree.find("NS.Class.Method(a: 1, b: 2)");
        assert!(found.is_some());
        assert_eq!(found.unwrap().aggregate_status(), TestStatus::NotRun);
    }

    #[test]
    fn parameterized_variant_does_not_match_different_method() {
        // "Method" should NOT match "MethodOther(..."
        let names = vec!["NS.Class.Method".to_string()];
        let tree = TestNode::new(&names).compress();

        assert!(tree.find("NS.Class.MethodOther(a: 1)").is_none());
        assert!(
            !TestNode::new(&names)
                .compress()
                .set_status("NS.Class.MethodOther(a: 1)", TestStatus::Passed)
        );
    }
}
