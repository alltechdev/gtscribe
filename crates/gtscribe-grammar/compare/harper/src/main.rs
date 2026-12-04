use harper_core::linting::{LintGroup, Linter};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::FstDictionary;
use harper_core::{Dialect, Document};
fn main() {
    let text = std::env::args().nth(1).unwrap_or("This is an test. He go to school.".into());
    let doc = Document::new_curated(&text, &PlainEnglish);
    let mut linter = LintGroup::new_curated(FstDictionary::curated(), Dialect::American);
    for l in linter.lint(&doc) { println!("{:?} {:?} {:?}", l.lint_kind, l.get_str(doc.get_full_content()), l.suggestions); }
}
