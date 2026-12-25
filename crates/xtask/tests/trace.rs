//! Tests of the traceability generator.
//!
//! Each test builds a small repository tree in a temporary directory and runs
//! the generator on it.
//!
//! Responsibilities: tags, links, rejected sources, the milestone gate and the
//! status column.
//!
//! Does not own: the content of this repository's documents.
//!
//! Dependencies: `xtask` library and the standard library.
//!
//! Constraints: tests run in parallel, so every test uses its own directory.

use std::fs;
use std::path::{Path, PathBuf};

use xtask::{OUTPUT, TagKind, check, generate, scan};

/// Requirements of the fixture: two in milestone M1 and one later.
const REQUIREMENTS: &str = "\
| ID | Requirement | Milestone |
|---|---|---|
| <a id=\"f-01\"></a>F-01 | First, a \\| b. | M1 |
| <a id=\"f-02\"></a>F-02 | Second. | M1 |
| <a id=\"f-03\"></a>F-03 | Third. | later |
";

/// Design of the fixture: one section that covers every requirement.
const ARCHITECTURE: &str = "## DS-01 Core, no I/O\n\nCovers: F-01, F-02, F-03\n";

/// Source of the fixture crate, with one tagged item of each common kind.
const SOURCE: &str = "\
//! Demo.

/// Engine.
pub struct Engine;

impl Engine {
    /// Receives.
    ///
    /// Satisfies: F-01, DS-01
    pub fn receive(&self) {}
}

/// Inner.
pub mod inner {
    //! Satisfies: F-02
}

/// Port.
///
/// Satisfies: F-03
pub trait Port {}
";

/// A fixture repository that is removed when dropped.
struct Tree(PathBuf);

impl Tree {
    /// Creates a valid tree; `name` must be unique among the tests.
    fn new(name: &str) -> Self {
        // The process ID keeps two test runs at once apart.
        let root = std::env::temp_dir().join(format!("xtask-{}-{name}", std::process::id()));
        let tree = Tree(root);
        tree.write("docs/requirements.md", REQUIREMENTS);
        tree.write("docs/architecture.md", ARCHITECTURE);
        tree.write("docs/process.md", "");
        tree.verification("", "", "none");
        tree.write("crates/demo/src/lib.rs", SOURCE);
        tree
    }

    /// Writes `text` to `path`, relative to the root, creating directories.
    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().expect("file has a parent")).expect("create directory");
        fs::write(path, text).expect("write fixture file");
    }

    /// Writes the verification document from table rows and a milestone list.
    fn verification(&self, evidence: &str, manual: &str, finished: &str) {
        self.write(
            "docs/verification.md",
            &format!(
                "## Evidence\n\n| ID | Evidence | Result |\n|---|---|---|\n{evidence}\n\
                 ## Manual test cases\n\n| ID | Test case | Verifies | Result |\n\
                 |---|---|---|---|\n{manual}\n\
                 ## Milestone status\n\nFinished milestones: {finished}\n"
            ),
        );
    }

    /// Returns the generated matrix; panics if generation fails.
    fn matrix(&self) -> String {
        generate(&self.0).expect("fixture is valid")
    }

    /// Returns the error text; panics if generation succeeds.
    fn error(&self) -> String {
        generate(&self.0)
            .expect_err("fixture is invalid")
            .to_string()
    }

    /// Returns the matrix row of requirement `id`.
    fn row(&self, id: &str) -> String {
        let start = format!("| [{id}]");
        let matrix = self.matrix();
        let row = matrix.lines().find(|line| line.starts_with(&start));
        row.expect("requirement has a row").to_owned()
    }
}

impl Drop for Tree {
    /// Removes the fixture directory.
    fn drop(&mut self) {
        // A leftover temporary directory is harmless, so the error is ignored.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One automated test case that verifies `id`, as source text.
fn test_source(case: &str, id: &str) -> String {
    format!("/// Test case: {case}\n/// Verifies: {id}\n#[test]\nfn works() {{}}\n")
}

/// Code cells link to the line of each tagged item.
///
/// Test case: PT-001
/// Verifies: P-09
#[test]
fn links_to_items() {
    let tree = Tree::new("links");
    let lib = "../crates/demo/src/lib.rs";

    assert!(
        tree.row("F-01")
            .contains(&format!("[`demo::Engine::receive`]({lib}#L10)"))
    );
    assert!(
        tree.row("F-02")
            .contains(&format!("[`demo::inner`]({lib}#L14)"))
    );
    assert!(
        tree.row("F-03")
            .contains(&format!("[`demo::Port`]({lib}#L21)"))
    );
}

/// The module path of an item comes from the file path.
///
/// Test case: PT-002
/// Verifies: P-09
#[test]
fn module_path_comes_from_file_path() {
    let source = "/// Satisfies: F-01\nfn run() {}\n";
    for (file, item) in [
        ("crates/demo/src/lib.rs", "demo::run"),
        ("crates/demo/src/usb.rs", "demo::usb::run"),
        ("crates/demo/src/usb/mod.rs", "demo::usb::run"),
        ("crates/demo/src/usb/bulk.rs", "demo::usb::bulk::run"),
        ("crates/demo/tests/engine.rs", "demo::engine::run"),
    ] {
        let tags = scan(source, Path::new(file), "demo").expect("valid source");
        assert_eq!(tags[0].item, item, "{file}");
        assert_eq!((tags[0].kind, tags[0].line), (TagKind::Satisfies, 2));
    }
}

/// Every requirement ID and test case ID in the matrix is a link.
///
/// Test case: PT-003
/// Verifies: P-09
#[test]
fn ids_are_links() {
    let tree = Tree::new("ids");
    tree.write("crates/demo/tests/t.rs", &test_source("TC-001", "F-01"));
    tree.verification(
        "",
        "| <a id=\"tc-900\"></a>TC-900 | Phone. | F-01 | pass |\n",
        "none",
    );
    let matrix = tree.matrix();
    let row = tree.row("F-01");

    assert!(row.starts_with(r"| [F-01](requirements.md#f-01) First, a \| b. |"));
    assert!(row.contains("[DS-01](architecture.md#ds-01-core-no-io)"));
    assert!(row.contains("[TC-001](#tc-001)"));
    assert!(row.contains("[TC-900](verification.md#tc-900)"));
    assert!(matrix.contains("## Test cases"));
    assert!(matrix.contains(
        "| <a id=\"tc-001\"></a>[TC-001](../crates/demo/tests/t.rs#L4) \
         | [F-01](requirements.md#f-01) | [`demo::t::works`](../crates/demo/tests/t.rs#L4) |"
    ));
}

/// Process requirements, design, tests and evidence are read from the process
/// document, listed apart and linked there.
///
/// Test case: PT-025
/// Verifies: P-07, P-09
#[test]
fn process_ids_are_listed_and_linked() {
    let tree = Tree::new("process");
    tree.write(
        "docs/process.md",
        "## Process requirements\n\n| ID | Requirement | Milestone |\n|---|---|---|\n\
         | <a id=\"p-01\"></a>P-01 | Traced. | M1 |\n\n\
         ## PS-01 Gates\n\nCovers: P-01\n\n\
         ## Evidence\n\n| ID | Evidence | Result |\n|---|---|---|\n| P-01 | Review. | pass |\n",
    );
    tree.write("crates/demo/tests/t.rs", &test_source("PT-001", "P-01"));
    let matrix = tree.matrix();
    let (software, process) = matrix
        .split_once("## Process requirements")
        .expect("process section");
    let row = tree.row("P-01");

    assert!(!software.contains("P-01"));
    assert!(process.contains(&row));
    assert!(row.starts_with("| [P-01](process.md#p-01) Traced. |"));
    assert!(row.contains("[PS-01](process.md#ps-01-gates)"));
    assert!(row.contains("[PT-001](#pt-001)"));
    assert!(row.contains("[evidence](process.md#evidence)"));
    assert!(matrix.contains("## Process test cases"));
}

/// An ID defined in the wrong document, or with a retired prefix, is rejected.
///
/// Test case: PT-026
/// Verifies: P-07
#[test]
fn ids_stay_in_their_document() {
    let tree = Tree::new("home");
    let table = |id: &str| {
        let anchor = id.to_ascii_lowercase();
        format!(
            "## Process requirements\n\n| ID | Requirement | Milestone |\n|---|---|---|\n\
             | <a id=\"{anchor}\"></a>{id} | Text. | M1 |\n"
        )
    };
    for (path, text) in [
        ("docs/process.md", table("F-09")),
        (
            "docs/process.md",
            "## DS-09 Gates\n\nCovers: F-01\n".to_owned(),
        ),
        ("docs/process.md", table("D-01")),
        (
            "docs/architecture.md",
            "## PS-01 Gates\n\nCovers: F-01\n".to_owned(),
        ),
        (
            "docs/requirements.md",
            format!("{REQUIREMENTS}| <a id=\"p-01\"></a>P-01 | x | M1 |\n"),
        ),
    ] {
        tree.write("docs/requirements.md", REQUIREMENTS);
        tree.write("docs/architecture.md", ARCHITECTURE);
        tree.write("docs/process.md", "");
        tree.write(path, &text);
        assert!(tree.error().starts_with(path), "{path}: {text}");
    }

    // Evidence and manual cases stay in their document too.
    tree.write("docs/architecture.md", ARCHITECTURE);
    tree.write("docs/requirements.md", REQUIREMENTS);
    tree.write("docs/process.md", &table("P-01"));
    tree.verification("| P-01 | Review. | pass |\n", "", "none");
    assert!(tree.error().starts_with("docs/verification.md:"));
    tree.verification(
        "",
        "| <a id=\"pt-900\"></a>PT-900 | x | F-01 | pass |\n",
        "none",
    );
    assert!(tree.error().starts_with("docs/verification.md:"));
    tree.verification("", "", "none");

    // A test case verifies only IDs of its own side.
    for (case, id) in [("TC-001", "P-01"), ("PT-001", "F-01")] {
        tree.write("crates/demo/tests/t.rs", &test_source(case, id));
        assert!(tree.error().contains(case), "{case} {id}");
    }
    tree.write("crates/demo/tests/t.rs", "");
    tree.verification(
        "",
        "| <a id=\"tc-900\"></a>TC-900 | x | P-01 | pass |\n",
        "none",
    );
    assert!(tree.error().contains("TC-900"));
    tree.verification("", "", "none");

    // A manual case of the process is defined and linked in its document.
    tree.write(
        "docs/process.md",
        &format!(
            "{}\n## Manual test cases\n\n| ID | Test case | Verifies | Result |\n\
             |---|---|---|---|\n| <a id=\"pt-900\"></a>PT-900 | x | P-01 | pass |\n",
            table("P-01")
        ),
    );
    assert!(tree.row("P-01").contains("[PT-900](process.md#pt-900)"));

    // A bad `Covers:` line is reported against the process document.
    tree.write("docs/requirements.md", REQUIREMENTS);
    tree.write("docs/process.md", "## PS-01 Gates\n\nCovers: F-99\n");
    assert!(tree.error().starts_with("docs/process.md:3: "));
}

/// Duplicate, missing and malformed test case IDs are rejected.
///
/// Test case: PT-004
/// Verifies: P-07
#[test]
fn bad_test_case_id_fails() {
    let tree = Tree::new("case-id");
    let test = "crates/demo/tests/t.rs";

    tree.write(test, "/// Verifies: F-01\n#[test]\nfn works() {}\n");
    assert!(tree.error().starts_with(&format!("{test}:3: ")));

    tree.write(test, &test_source("TC-1", "F-01"));
    assert!(tree.error().starts_with(&format!("{test}:4: ")));

    tree.write(test, &test_source("TC-001", "F-01"));
    tree.write("crates/demo/tests/u.rs", &test_source("TC-001", "F-02"));
    let error = tree.error();
    assert!(error.starts_with("crates/demo/tests/u.rs:4: "), "{error}");
    assert!(error.contains("TC-001"));
}

/// An ID that no document defines is rejected, wherever it appears.
///
/// Test case: PT-005
/// Verifies: P-07
#[test]
fn unknown_id_fails() {
    let tree = Tree::new("unknown");
    for id in ["F-99", "DS-99"] {
        tree.write(
            "crates/demo/src/lib.rs",
            &format!("/// Satisfies: {id}\nfn f() {{}}\n"),
        );
        let error = tree.error();
        assert!(error.starts_with("crates/demo/src/lib.rs:2: "), "{error}");
        assert!(error.contains(id));
    }
    tree.write("crates/demo/src/lib.rs", SOURCE);

    tree.write("docs/architecture.md", "## DS-01 Core\n\nCovers: F-99\n");
    assert!(tree.error().starts_with("docs/architecture.md:3: "));
    tree.write("docs/architecture.md", ARCHITECTURE);

    tree.verification("| F-99 | Review. | pass |\n", "", "none");
    assert!(tree.error().contains("F-99"));
}

/// A tag that cannot be assigned to an item is an error, not silently lost.
///
/// Test case: PT-006
/// Verifies: P-07
#[test]
fn tag_on_unsupported_item_fails() {
    let tree = Tree::new("unsupported");
    tree.write(
        "crates/demo/src/lib.rs",
        "/// Satisfies: F-01\nuse std::fs;\n",
    );
    assert!(tree.error().starts_with("crates/demo/src/lib.rs:1: "));
}

/// `check` fails when the committed matrix no longer matches the sources.
///
/// Test case: PT-007
/// Verifies: P-06
#[test]
fn stale_file_fails() {
    let tree = Tree::new("stale");
    assert!(check(&tree.0).is_err(), "a missing file is stale");

    tree.write(OUTPUT, &tree.matrix());
    check(&tree.0).expect("fresh file");

    tree.write("crates/demo/src/lib.rs", &SOURCE.replace("F-02", "F-01"));
    assert!(check(&tree.0).is_err());
}

/// A finished milestone requires design, and evidence or code with a test.
///
/// Test case: PT-008
/// Verifies: P-08
#[test]
fn finished_milestone_gap_fails() {
    let tree = Tree::new("gap");
    let test = "crates/demo/tests/t.rs";
    // F-01 and F-02 have code; only F-01 gets a test.
    tree.write(test, &test_source("TC-001", "F-01"));
    tree.verification("", "", "M1");
    assert!(tree.error().contains("F-02"));

    tree.verification("| F-02 | Review. | pass |\n", "", "M1");
    tree.matrix();

    tree.write(
        "docs/architecture.md",
        "## DS-01 Core\n\nCovers: F-01, F-03\n",
    );
    let error = tree.error();
    assert!(
        error.contains("F-02") && error.contains("design"),
        "{error}"
    );

    // A test without code does not finish a requirement.
    tree.write("docs/architecture.md", ARCHITECTURE);
    tree.write("crates/demo/src/lib.rs", "//! Demo.\n");
    assert!(tree.error().contains("F-01"));

    tree.verification("", "", "M9");
    assert!(
        tree.error().contains("M9"),
        "a typo must not disable the gate"
    );
}

/// The status follows from code, tests, manual results and evidence.
///
/// Test case: PT-009
/// Verifies: P-08
#[test]
fn status_column() {
    let tree = Tree::new("status");
    tree.write("crates/demo/src/lib.rs", "/// Satisfies: F-01\nfn f() {}\n");
    assert!(tree.row("F-01").ends_with("| implemented |"));
    assert!(tree.row("F-02").ends_with("| planned |"));

    for (result, status) in [
        ("pass", "verified"),
        ("fail", "planned"),
        ("not run", "planned"),
    ] {
        let manual = format!("| <a id=\"tc-900\"></a>TC-900 | Phone. | F-02 | {result} |\n");
        tree.verification("", &manual, "none");
        assert!(
            tree.row("F-02").ends_with(&format!("| {status} |")),
            "{result}"
        );
    }

    tree.verification("| F-02 | Review. | pass |\n", "", "none");
    assert!(tree.row("F-02").ends_with("| verified |"));
    assert!(
        tree.row("F-02")
            .contains("[evidence](verification.md#evidence)")
    );

    tree.write("crates/demo/tests/t.rs", &test_source("TC-001", "F-01"));
    assert!(tree.row("F-01").ends_with("| verified |"));
}

/// Path of the fixture crate root.
const LIB: &str = "crates/demo/src/lib.rs";
/// Path of a fixture integration test.
const TEST: &str = "crates/demo/tests/t.rs";

impl Tree {
    /// Describes how generation failed to report an error at `at`, if it did.
    fn missed(&self, label: &str, at: &str) -> Option<String> {
        match generate(&self.0) {
            Ok(_) => Some(format!("{label}: accepted")),
            Err(e) if !e.to_string().starts_with(at) => Some(format!("{label}: {e}")),
            Err(_) => None,
        }
    }

    /// Writes each source to `path` and requires an error at the given line.
    fn rejects(&self, path: &str, cases: &[(&str, usize)]) {
        let missed: Vec<String> = cases
            .iter()
            .filter_map(|(source, line)| {
                self.write(path, source);
                self.missed(source, &format!("{path}:{line}: "))
            })
            .collect();
        assert!(missed.is_empty(), "{missed:#?}");
    }
}

/// Test tags are only accepted on tests that always run.
///
/// Test case: PT-010
/// Verifies: P-08
#[test]
fn verifies_needs_a_test_that_runs() {
    let tree = Tree::new("runs");
    let tags = "/// Test case: TC-001\n/// Verifies: F-01\n";
    let on = |rest: &str| format!("{tags}{rest}\n");
    tree.rejects(
        TEST,
        &[
            (&on("fn helper() {}"), 3),
            (&on("struct S;"), 3),
            (&on("#[test]\n#[ignore]\nfn t() {}"), 5),
            (&on("#[test]\n#[cfg_attr(miri, ignore)]\nfn t() {}"), 5),
            (&on("#[cfg(unix)]\n#[test]\nfn t() {}"), 5),
            (&on("#[test]\n#[cfg_attr(unix, cfg(any()))]\nfn t() {}"), 5),
        ],
    );
}

/// A test is a check, not an implementation.
///
/// Test case: PT-011
/// Verifies: P-08
#[test]
fn satisfies_on_a_test_fails() {
    let tree = Tree::new("satisfies-test");
    tree.rejects(TEST, &[("/// Satisfies: F-01\n#[test]\nfn t() {}\n", 3)]);
}

/// A row that cannot be parsed is reported, not skipped.
///
/// Test case: PT-012
/// Verifies: P-07
#[test]
fn unparsed_rows_fail() {
    let tree = Tree::new("rows");
    let path = "docs/requirements.md";
    let anchored = "<a id=\"f-04\"></a>F-04";
    tree.write(path, REQUIREMENTS);
    tree.write(
        "docs/verification.md",
        "## Other\n\n| ID | Evidence | Result |\n|---|---|---|\n| F-01 | x | pass |\n\n\
         Finished milestones: none\n",
    );
    assert_eq!(
        tree.missed("table in another section", "docs/verification.md:5: "),
        None
    );
    tree.verification("", "", "none");
    tree.rejects(
        path,
        &[
            (&format!("{REQUIREMENTS}| F-4 | Bad. | M1 |\n"), 6),
            (&format!("{REQUIREMENTS}\n{anchored} in prose.\n"), 7),
            (
                &format!(
                    "{REQUIREMENTS}\n| Id | R | M |\n|---|---|---|\n| {anchored} | x | M1 |\n"
                ),
                9,
            ),
        ],
    );
}

/// The milestone gate cannot be switched off by a malformed line.
///
/// Test case: PT-013
/// Verifies: P-08
#[test]
fn malformed_milestones_fail() {
    let tree = Tree::new("milestones");
    let mut missed = Vec::new();
    for finished in ["none\nFinished milestones: none", "", "M1,"] {
        tree.verification("| F-01 | x | pass |\n| F-02 | x | pass |\n", "", finished);
        missed.extend(tree.missed(finished, "docs/verification.md"));
    }
    tree.verification("", "", "none");
    for milestone in ["soon", "m1", "M10", ""] {
        let row = format!("| F-03 | Third. | {milestone} |");
        tree.write(
            "docs/requirements.md",
            &REQUIREMENTS.replace("Third. | later |", &format!("Third. | {milestone} |")),
        );
        missed.extend(tree.missed(&row, "docs/requirements.md:5: "));
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// A tag that does not count is reported instead of ignored.
///
/// Test case: PT-014
/// Verifies: P-07
#[test]
fn misplaced_or_malformed_tags_fail() {
    let tree = Tree::new("misplaced");
    tree.rejects(
        LIB,
        &[
            ("/// Satisfies: F-01,\nfn f() {}\n", 2),
            ("/// Satisfies: F-01,, F-02\nfn f() {}\n", 2),
            ("// Satisfies: F-01\nfn f() {}\n", 1),
            ("fn f() {\n    /* verifies F-01 */\n}\n", 2),
            ("/// satisfies: F-01\nfn f() {}\n", 1),
            ("/// Satisfies F-01\nfn f() {}\n", 1),
            ("/// TEST CASE: TC-001\nfn f() {}\n", 1),
            ("macro_rules! m {\n    () => {\n        /// Satisfies: F-01\n        fn f() {}\n    };\n}\n", 3),
        ],
    );
    // Text in string literals and prose without an ID are not tags.
    tree.write(
        LIB,
        "/// Lists what it satisfies.\nfn f() -> &'static str {\n    \"// Satisfies: F-99\"\n}\n\
         const R: &str = r#\"\n// Verifies: F-99\n\"#;\n",
    );
    tree.matrix();
}

/// Every Rust file of a crate and of the fuzz package is scanned.
///
/// Test case: PT-015
/// Verifies: P-07
#[test]
fn all_rust_files_are_scanned() {
    let tree = Tree::new("files");
    let bad = "/// Satisfies: F-99\nfn f() {}\n";
    let mut missed = Vec::new();
    for path in [
        "crates/demo/build.rs",
        "crates/demo/benches/b.rs",
        "crates/demo/examples/e.rs",
        "fuzz/fuzz_targets/t.rs",
    ] {
        tree.write(path, bad);
        missed.extend(tree.missed(path, &format!("{path}:2: ")));
        fs::remove_file(tree.0.join(path)).expect("remove fixture file");
    }
    assert!(missed.is_empty(), "{missed:#?}");
    tree.write("crates/demo/target/debug/out.rs", bad);
    tree.write("fuzz/target/out.rs", bad);
    tree.matrix();
}

/// Design headings and `Covers:` lines are validated; code blocks are not.
///
/// Test case: PT-016
/// Verifies: P-07
#[test]
fn malformed_design_fails() {
    let tree = Tree::new("design");
    let path = "docs/architecture.md";
    tree.write("crates/demo/src/lib.rs", "");
    tree.rejects(
        path,
        &[
            (
                &format!("{ARCHITECTURE}\n## DS-2 Short\n\nCovers: F-01\n"),
                5,
            ),
            (
                &format!("{ARCHITECTURE}\n## DS-002 Long\n\nCovers: F-01\n"),
                5,
            ),
            (
                &format!("{ARCHITECTURE}\n### DS-02 Deep\n\nCovers: F-01\n"),
                5,
            ),
            ("## DS-01 Core\n\nCovers: F-01,\n", 3),
        ],
    );
    tree.write(
        path,
        &format!("{ARCHITECTURE}\n```text\n## DS-09 Example\n```\n"),
    );
    tree.matrix();
}

/// Evidence counts only with result `pass` and outside comments and fences.
///
/// Test case: PT-017
/// Verifies: P-08
#[test]
fn only_passing_evidence_counts() {
    let tree = Tree::new("evidence");
    tree.verification("| F-02 | x |\n", "", "none");
    assert!(generate(&tree.0).is_err(), "a row without a result");
    let mut missed = Vec::new();
    for rows in [
        "| F-02 | x | fail |\n",
        "| F-02 | x | not run |\n",
        "| F-02 | x | pass |\n| F-02 | y | fail |\n",
        "<!--\n| F-02 | x | pass |\n-->\n",
        "```\n| F-02 | x | pass |\n```\n",
    ] {
        tree.verification(rows, "", "none");
        if tree.row("F-02").ends_with("| verified |") {
            missed.push(rows);
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// A manual case that has not passed outweighs every other proof.
///
/// Test case: PT-018
/// Verifies: P-08
#[test]
fn unpassed_manual_case_blocks() {
    let tree = Tree::new("manual-blocks");
    tree.write(TEST, &test_source("TC-001", "F-01"));
    let evidence = "| F-01 | x | pass |\n| F-02 | x | pass |\n";
    let mut missed = Vec::new();
    for result in ["fail", "not run"] {
        let manual = format!("| <a id=\"tc-900\"></a>TC-900 | Phone. | F-01 | {result} |\n");
        tree.verification(evidence, &manual, "none");
        if tree.row("F-01").ends_with("| verified |") {
            missed.push(format!("{result}: verified"));
        }
        tree.verification(evidence, &manual, "M1");
        missed.extend(tree.missed(result, "F-01: "));
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// Only the crate-relative directory decides the module path.
///
/// Test case: PT-019
/// Verifies: P-09
#[test]
fn module_named_tests_keeps_its_path() {
    let source = "/// Satisfies: F-01\nfn f() {}\n";
    let mut missed = Vec::new();
    for (file, item) in [
        ("crates/demo/src/usb/tests.rs", "demo::usb::tests::f"),
        ("crates/demo/src/usb/src/a.rs", "demo::usb::src::a::f"),
        ("crates/demo/build.rs", "demo::build::f"),
    ] {
        let tags = scan(source, Path::new(file), "demo").expect("valid source");
        if tags[0].item != item {
            missed.push(format!("{file}: {}", tags[0].item));
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// Tags shown in a documentation example are not tags.
///
/// Test case: PT-020
/// Verifies: P-07
#[test]
fn fenced_doc_examples_are_ignored() {
    let tree = Tree::new("fenced");
    tree.write(
        LIB,
        "/// ```text\n/// Satisfies: F-99\n/// ```\nfn f() {}\n\n\
         /**\n * ~~~\n * // Verifies: F-99\n * ~~~\n */\nfn g() {}\n",
    );
    tree.matrix();
}

/// A manual case must say what it checks.
///
/// Test case: PT-021
/// Verifies: P-07
#[test]
fn manual_case_without_target_fails() {
    let tree = Tree::new("no-target");
    let manual = "| <a id=\"tc-900\"></a>TC-900 | Phone. |  | pass |\n";
    tree.verification("", manual, "none");
    assert_eq!(tree.missed("empty Verifies", "docs/verification.md:"), None);
}

/// A row that Markdown shows but the parser drops is an error.
///
/// Test case: PT-022
/// Verifies: P-07
#[test]
fn dropped_rows_fail() {
    let tree = Tree::new("dropped");
    let mut missed = Vec::new();
    for (rows, line) in [
        ("| F-01 | x | pass |\nF-02 | x | fail |\n", 6),
        ("| F-01 | x | pass |\n\n| F-02 | x | fail |\n", 7),
    ] {
        tree.verification(rows, "", "none");
        missed.extend(tree.missed(rows, &format!("docs/verification.md:{line}: ")));
    }
    tree.verification("", "", "none");
    for (rows, line) in [("F-04 | x | M1 |\n", 6), ("\n| F-04 | x | M1 |\n", 7)] {
        tree.write("docs/requirements.md", &format!("{REQUIREMENTS}{rows}"));
        missed.extend(tree.missed(rows, &format!("docs/requirements.md:{line}: ")));
    }
    assert!(missed.is_empty(), "{missed:#?}");

    // A table with another header may list IDs.
    let other = "\n| Method | Requirements |\n|---|---|\n| F-01 | Review |\n";
    tree.write("docs/requirements.md", &format!("{REQUIREMENTS}{other}"));
    tree.matrix();
}

/// Failed evidence outweighs an automated test.
///
/// Test case: PT-023
/// Verifies: P-08
#[test]
fn failed_evidence_blocks() {
    let tree = Tree::new("failed-evidence");
    tree.write(TEST, &test_source("TC-001", "F-01"));
    let rows = "| F-01 | x | fail |\n| F-02 | x | pass |\n";
    tree.verification(rows, "", "M1");
    assert_eq!(tree.missed("finished", "F-01: "), None);
    tree.verification(rows, "", "none");
    assert!(!tree.row("F-01").ends_with("| verified |"));
}

/// A list that wraps onto the next line is not silently cut short.
///
/// Test case: PT-024
/// Verifies: P-07
#[test]
fn wrapped_lists_fail() {
    let tree = Tree::new("wrapped");
    let mut missed = Vec::new();
    for tags in [
        "/// Satisfies: F-01\n/// F-02",
        "/// Satisfies: F-01\n/// , F-02",
        "/// Satisfies: F-01\n/// `DS-01`",
    ] {
        tree.write(LIB, &format!("{tags}\nfn f() {{}}\n"));
        missed.extend(tree.missed(tags, &format!("{LIB}:3: ")));
    }
    let wrapped = "/// Test case: TC-001\n/// Verifies: F-01\n/// F-02\n#[test]\nfn t() {}\n";
    tree.write(LIB, wrapped);
    missed.extend(tree.missed(wrapped, &format!("{LIB}:5: ")));
    tree.write(LIB, SOURCE);

    for list in ["F-01\nF-02, F-03", "F-01\n, F-02, F-03"] {
        tree.write(
            "docs/architecture.md",
            &format!("## DS-01 Core\n\nCovers: {list}\n"),
        );
        missed.extend(tree.missed(list, "docs/architecture.md:4: "));
    }
    tree.write("docs/architecture.md", ARCHITECTURE);
    let evidence = "| F-01 | x | pass |\n| F-02 | x | pass |\n";
    for finished in ["M1\nM2", "M1\nM2, M3", "M1\n, M2, M3"] {
        tree.verification(evidence, "", finished);
        missed.extend(tree.missed(finished, "docs/verification.md:"));
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// A requirement that the documents name as partly verified is not shown as
/// verified, and the name must be a requirement.
///
/// Test case: PT-027
/// Verifies: P-07
#[test]
fn partly_covered_requirements_are_marked() {
    let tree = Tree::new("partly");
    tree.write("docs/requirements.md", REQUIREMENTS);
    let evidence = "| F-01 | x | pass |\n| F-02 | x | pass |\n";
    tree.verification(evidence, "", "none\n\nPartly verified: F-01");
    assert!(
        tree.row("F-01").ends_with("| partly verified |"),
        "{}",
        tree.row("F-01")
    );
    assert!(
        tree.row("F-02").ends_with("| verified |"),
        "{}",
        tree.row("F-02")
    );

    // Each of these would otherwise leave a requirement shown as verified.
    for list in [
        "Partly verified: F-99",
        "Partly verified: F-01\nF-02",
        "Partly verified: F-01\n, F-02",
        "- Partly verified: F-01",
        "Partly Verified: F-01",
    ] {
        tree.verification(evidence, "", &format!("none\n\n{list}"));
        assert!(
            tree.missed(list, "docs/verification.md:").is_none(),
            "{list}"
        );
    }
}

/// Items are listed under the name of the package, not of its directory. A
/// manifest whose name cannot be read is an error.
///
/// Test case: PT-028
/// Verifies: P-06
#[test]
fn items_are_listed_under_the_package_name() {
    let tree = Tree::new("package-name");
    tree.write("docs/requirements.md", REQUIREMENTS);
    tree.verification("", "", "none");
    tree.write(
        "crates/folder/Cargo.toml",
        "[lib]\nname = \"not-this\"\n\n[package]\nversion = \"1.0.0\"\nname = \"real-name\" # own\n",
    );
    tree.write(
        "crates/folder/src/lib.rs",
        "/// Does it.\n///\n/// Satisfies: F-01\npub fn act() {}\n",
    );
    assert!(
        tree.row("F-01").contains("`real_name::act`"),
        "{}",
        tree.row("F-01")
    );

    tree.write("crates/folder/Cargo.toml", "[package]\nname = 'quoted'\n");
    assert!(tree.error().contains("Cargo.toml"), "{}", tree.error());
}
