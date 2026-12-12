//! Export the embedded vocabulary in its original ordering.
use pgterm_sql_literals::Lexicon;

fn main() -> serde_json::Result<()> {
    let words = Lexicon::load()?;
    // Serialize the map directly so no intermediate JSON object can reorder it.
    serde_json::to_writer(
        std::io::stdout().lock(),
        &(
            words.keywords,
            words.functions,
            words.datatypes,
            words.reserved,
        ),
    )
}
