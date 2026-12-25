//! Extraction of traceability tags from Rust doc comments.
//!
//! Responsibilities: find `Satisfies:`, `Verifies:` and `Test case:` lines,
//! name and locate the item that carries each of them, and reject tags that
//! would not count.
//!
//! Does not own: whether the IDs exist; [`crate::generate`] checks that.
//!
//! Dependencies: `syn`, `proc-macro2` (`span-locations`).
//!
//! Constraints: sources are parsed, not compiled, so `cfg` and `#[path]` are
//! ignored and macro expansions are not seen.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use proc_macro2::{Ident, Span, TokenStream, TokenTree};
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Lit, Meta};

use crate::TraceError;
use crate::comments::{Fence, comment_lines, continues_list, mentions_tag};

/// Start of a doc line that names what an item implements.
const SATISFIES: &str = "Satisfies:";
/// Start of a doc line that names what a test checks.
const VERIFIES: &str = "Verifies:";
/// Start of a doc line that gives a test its permanent ID.
const TEST_CASE: &str = "Test case:";
/// Digits in a test case ID (`TC-nnn`, `PT-nnn`), as defined in PS-02.
const TEST_CASE_DIGITS: usize = 3;

/// Kind of link from an item to requirement or design IDs.
///
/// # Thread safety
///
/// Plain value; `Send` and `Sync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagKind {
    /// The item implements the IDs.
    Satisfies,
    /// The item is an automated test of the IDs.
    Verifies,
}

/// One tag line of one item. Owns its data.
///
/// # Thread safety
///
/// `Send` and `Sync`.
#[derive(Clone, Debug)]
pub struct Tag {
    /// Kind of the link.
    pub kind: TagKind,
    /// Referenced IDs, not yet checked against the documents; never empty.
    pub ids: Vec<String>,
    /// `TC-nnn` or `PT-nnn` of the test; `Some` exactly when `kind` is `Verifies`.
    pub test_case: Option<String>,
    /// Path of the item, such as `aa_core::Engine::receive`.
    pub item: String,
    /// File as passed to [`scan`].
    pub file: PathBuf,
    /// 1-based line of the item name.
    pub line: usize,
}

/// Returns the tags of all items in `source`, in source order.
///
/// `file` is relative to the repository root. It is only used for links, errors
/// and the module path; it is not read. `crate_name` is the first segment of
/// every item path.
///
/// # Errors
///
/// Returns an error if `source` is not valid Rust, if a tag is incomplete,
/// malformed or on an item that may not carry it, or if a comment looks like a
/// tag but is not read as one.
///
/// # Thread safety
///
/// Does not block and is safe to call from any thread.
pub fn scan(source: &str, file: &Path, crate_name: &str) -> Result<Vec<Tag>, TraceError> {
    let ast = syn::parse_file(source)
        .map_err(|error| TraceError::at(file, error.span().start().line, error))?;
    let mut scanner = Scanner {
        file,
        path: module_path(file, crate_name),
        tags: Vec::new(),
        consumed: HashSet::new(),
        error: None,
    };
    scanner.visit_file(&ast);
    if let Some(error) = scanner.error {
        return Err(error);
    }
    check_comments(source, file, &scanner.consumed)?;
    Ok(scanner.tags)
}

/// Fails on a comment line that looks like a tag but was not read as one.
///
/// This catches `//` comments, macro bodies, unsupported items and misspelled
/// tags, which would otherwise be missing from the matrix without notice.
fn check_comments(source: &str, file: &Path, consumed: &HashSet<usize>) -> Result<(), TraceError> {
    let comments = comment_lines(source).map_err(|e| TraceError::at(file, 1, e))?;
    let (mut fence, mut previous) = (Fence::default(), 0);
    for (line, text) in comments {
        // A fence cannot continue across code between two comments.
        if line > previous + 1 {
            fence = Fence::default();
        }
        previous = line;
        let text = text.trim_start_matches(['/', '!', '*', ' ', '\t']);
        if !fence.hides(text) && !consumed.contains(&line) && mentions_tag(text) {
            let message = "not read as a tag; start a doc line of an item with \
                           `Satisfies:`, `Verifies:` or `Test case:`";
            return Err(TraceError::at(file, line, message));
        }
    }
    Ok(())
}

/// Module path of `file`: `crates/x/src/a/b.rs` is `crate::a::b`.
///
/// Integration tests keep their file name, so `tests/a.rs` is `crate::a`.
/// Other directories, such as `benches`, stay part of the path.
fn module_path(file: &Path, crate_name: &str) -> Vec<String> {
    let mut parts: Vec<String> = file
        .with_extension("")
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    // Drop the crate directory: `crates/<name>` or `fuzz`.
    let prefix = match parts.first().map(String::as_str) {
        Some("crates") => 2,
        Some("fuzz") => 1,
        _ => 0,
    };
    parts.drain(..prefix.min(parts.len()));
    match parts.first().map(String::as_str) {
        Some("src") => {
            parts.remove(0);
            // Crate roots and `mod.rs` add no segment of their own.
            if parts
                .last()
                .is_some_and(|n| matches!(n.as_str(), "lib" | "main" | "mod"))
            {
                parts.pop();
            }
        }
        Some("tests") => {
            parts.remove(0);
        }
        _ => {}
    }
    parts.insert(0, crate_name.to_owned());
    parts
}

/// Text of a `#[doc = "..."]` attribute, which is what doc comments become.
fn doc_text(attr: &Attribute) -> Option<String> {
    let Meta::NameValue(meta) = &attr.meta else {
        return None;
    };
    match &meta.value {
        Expr::Lit(expr) if meta.path.is_ident("doc") => match &expr.lit {
            Lit::Str(text) => Some(text.value()),
            _ => None,
        },
        _ => None,
    }
}

/// Doc lines of an item outside fenced examples, with their line numbers.
fn doc_lines(attrs: &[Attribute]) -> Vec<(usize, String)> {
    let mut fence = Fence::default();
    let mut lines = Vec::new();
    for attr in attrs {
        let Some(text) = doc_text(attr) else { continue };
        // A `/** */` comment is one attribute with several lines.
        for (line, doc) in (attr.pound_token.span.start().line..).zip(text.lines()) {
            let doc = doc.trim_start().trim_start_matches('*').trim();
            if !fence.hides(doc) {
                lines.push((line, doc.to_owned()));
            }
        }
    }
    lines
}

/// IDs of a comma-separated list; `None` if any entry is empty.
pub(crate) fn split_ids(list: &str) -> Option<Vec<String>> {
    list.split(',')
        .map(|id| Some(id.trim().to_owned()).filter(|id| !id.is_empty()))
        .collect()
}

/// Whether a test function may be skipped or compiled out (`ignore`, `cfg`).
fn may_not_run(attr: &Attribute) -> bool {
    let path = attr.path();
    let conditional = match &attr.meta {
        Meta::List(list) if path.is_ident("cfg_attr") => disables(list.tokens.clone()),
        _ => false,
    };
    path.is_ident("ignore") || path.is_ident("cfg") || conditional
}

/// Whether the arguments of a `cfg_attr` can add `ignore` or `cfg`.
fn disables(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => ident == "ignore" || ident == "cfg",
        TokenTree::Group(group) => disables(group.stream()),
        _ => false,
    })
}

/// The tag lines of one item, before they are validated against it.
#[derive(Default)]
struct ItemTags {
    /// IDs of all `Satisfies:` lines.
    satisfies: Vec<String>,
    /// IDs of all `Verifies:` lines.
    verifies: Vec<String>,
    /// Values of all `Test case:` lines.
    cases: Vec<String>,
}

impl ItemTags {
    /// Adds one doc line and returns whether it was a tag line.
    ///
    /// Fails if a list is empty or has an empty entry.
    fn read(&mut self, doc: &str) -> Result<bool, &'static str> {
        if let Some(list) = doc.strip_prefix(SATISFIES) {
            self.satisfies
                .extend(split_ids(list).ok_or("empty entry in `Satisfies:`")?);
        } else if let Some(list) = doc.strip_prefix(VERIFIES) {
            self.verifies
                .extend(split_ids(list).ok_or("empty entry in `Verifies:`")?);
        } else if let Some(id) = doc.strip_prefix(TEST_CASE) {
            self.cases.push(id.trim().to_owned());
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// Whether there are several `Test case:` lines or a malformed ID.
    fn bad_cases(&self) -> bool {
        self.cases.len() > 1 || self.cases.iter().any(|id| !is_test_case_id(id))
    }

    /// Fails if the tags are inconsistent or the item may not carry them.
    fn validate(&self, attrs: &[Attribute]) -> Result<(), &'static str> {
        let is_test = attrs
            .iter()
            .any(|a| a.path().segments.last().is_some_and(|s| s.ident == "test"));
        let checks = !self.verifies.is_empty() || !self.cases.is_empty();
        if self.bad_cases() {
            Err("expected one `Test case: TC-nnn` or `PT-nnn` line")
        } else if checks && !is_test {
            Err("`Verifies:` is only accepted on a `#[test]` function")
        } else if checks && attrs.iter().any(may_not_run) {
            Err("a tagged test must not have `ignore` or `cfg`")
        } else if self.cases.is_empty() != self.verifies.is_empty() {
            Err("`Verifies:` and `Test case:` must be used together")
        } else if is_test && !self.satisfies.is_empty() {
            Err("`Satisfies:` is not accepted on a test")
        } else {
            Ok(())
        }
    }
}

/// Whether `text` is exactly `len` ASCII digits.
pub(crate) fn is_digits(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `id` has the form `TC-nnn` or `PT-nnn`.
pub(crate) fn is_test_case_id(id: &str) -> bool {
    id.strip_prefix("TC-")
        .or_else(|| id.strip_prefix("PT-"))
        .is_some_and(|n| is_digits(n, TEST_CASE_DIGITS))
}

/// Visitor state while walking one file.
struct Scanner<'a> {
    /// File being scanned.
    file: &'a Path,
    /// Path segments of the enclosing item.
    path: Vec<String>,
    /// Tags found so far.
    tags: Vec<Tag>,
    /// Lines that were read as tags of an item.
    consumed: HashSet<usize>,
    /// First error; the visitor cannot return early, so it is kept here.
    error: Option<TraceError>,
}

impl Scanner<'_> {
    /// Keeps the first error.
    fn fail(&mut self, line: usize, message: &str) {
        self.error
            .get_or_insert_with(|| TraceError::at(self.file, line, message));
    }

    /// Records the tags in `attrs` for the item at the current path.
    fn tag(&mut self, attrs: &[Attribute], line: usize) {
        let mut tags = ItemTags::default();
        // The line on which an ID list would continue.
        let mut after_list = None;
        for (number, doc) in doc_lines(attrs) {
            if after_list == Some(number) && continues_list(&doc) {
                self.fail(line, "an ID list must be on one line");
            }
            let is_list = doc.starts_with(SATISFIES) || doc.starts_with(VERIFIES);
            after_list = is_list.then_some(number + 1);
            match tags.read(&doc) {
                Ok(true) => {
                    self.consumed.insert(number);
                }
                Ok(false) => {}
                Err(message) => self.fail(line, message),
            }
        }
        if let Err(message) = tags.validate(attrs) {
            self.fail(line, message);
        }
        self.push(TagKind::Satisfies, tags.satisfies, None, line);
        // `validate` rejects a second case, so the last one is the only one.
        self.push(TagKind::Verifies, tags.verifies, tags.cases.pop(), line);
    }

    /// Adds a tag unless there are no IDs.
    fn push(&mut self, kind: TagKind, ids: Vec<String>, test_case: Option<String>, line: usize) {
        if !ids.is_empty() {
            self.tags.push(Tag {
                kind,
                ids,
                test_case,
                item: self.path.join("::"),
                file: self.file.to_owned(),
                line,
            });
        }
    }

    /// Tags the item `name` and walks its children inside its path.
    fn item(
        &mut self,
        name: String,
        span: Span,
        attrs: &[Attribute],
        walk: impl FnOnce(&mut Self),
    ) {
        self.path.push(name);
        self.tag(attrs, span.start().line);
        walk(self);
        self.path.pop();
    }

    /// [`Self::item`] for the common case of an item named by an identifier.
    fn named(&mut self, ident: &Ident, attrs: &[Attribute], walk: impl FnOnce(&mut Self)) {
        self.item(ident.to_string(), ident.span(), attrs, walk);
    }
}

/// Implements `Visit` methods for node types that have `ident` and `attrs`.
macro_rules! visit_named {
    ($($method:ident: $node:ident),+ $(,)?) => {
        $(/// Tags the node and walks its children inside its path.
        fn $method(&mut self, node: &'ast syn::$node) {
            self.named(&node.ident, &node.attrs, |s| visit::$method(s, node));
        })+
    };
}

impl<'ast> Visit<'ast> for Scanner<'_> {
    visit_named!(
        visit_item_mod: ItemMod,
        visit_item_struct: ItemStruct,
        visit_item_enum: ItemEnum,
        visit_item_union: ItemUnion,
        visit_item_trait: ItemTrait,
        visit_item_type: ItemType,
        visit_item_const: ItemConst,
        visit_item_static: ItemStatic,
        visit_variant: Variant,
        visit_impl_item_const: ImplItemConst,
        visit_impl_item_type: ImplItemType,
        visit_trait_item_const: TraitItemConst,
        visit_trait_item_type: TraitItemType,
    );

    /// Tags the file's `//!` lines, then walks its items.
    fn visit_file(&mut self, node: &'ast syn::File) {
        // `//!` tags belong to the module of the file; link to the first line
        // of its doc comment.
        let line = node
            .attrs
            .first()
            .map_or(1, |a| a.pound_token.span.start().line);
        self.tag(&node.attrs, line);
        visit::visit_file(self, node);
    }

    /// Tags a free function and walks its body.
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.named(&node.sig.ident, &node.attrs, |s| {
            visit::visit_item_fn(s, node);
        });
    }

    /// Tags a method and walks its body.
    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.named(&node.sig.ident, &node.attrs, |s| {
            visit::visit_impl_item_fn(s, node);
        });
    }

    /// Tags a trait method and walks its body.
    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        self.named(&node.sig.ident, &node.attrs, |s| {
            visit::visit_trait_item_fn(s, node);
        });
    }

    /// Tags an `impl` block under the name of its type.
    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        // An `impl` has no name of its own; use the type it is for.
        let name = match &*node.self_ty {
            syn::Type::Path(ty) => ty.path.segments.last().map(|s| s.ident.to_string()),
            _ => None,
        };
        let name = name.unwrap_or_else(|| "impl".to_owned());
        self.item(name, node.impl_token.span, &node.attrs, |s| {
            visit::visit_item_impl(s, node);
        });
    }

    /// Tags a named field; a tuple field has no name to tag.
    fn visit_field(&mut self, node: &'ast syn::Field) {
        match &node.ident {
            Some(ident) => self.named(ident, &node.attrs, |s| visit::visit_field(s, node)),
            None => visit::visit_field(self, node),
        }
    }
}
