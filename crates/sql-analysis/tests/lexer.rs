use pgterm_sql_analysis::lexer::{Kind, tokens};

#[test]
fn spans_borrow_the_original_text_across_unicode_and_multiline_tokens() {
    let sql = "sElEcT 订单.编号, $$甲;乙$$ FROM 订单\nLEFT OUTER JOIN t ON true; -- 🙂";
    let mut cursor = 0;
    let mut keywords = Vec::new();
    for token in tokens(sql) {
        assert_eq!(cursor, token.start);
        assert_eq!(token.text, &sql[token.start..token.end]);
        cursor = token.end;
        if token.is_keyword() {
            keywords.push(token.text);
        }
        if token.text.starts_with("$$") {
            assert_eq!(token.kind, Kind::String);
            assert_eq!(token.text, "$$甲;乙$$");
        }
    }
    assert_eq!(cursor, sql.len());
    assert!(keywords.contains(&"sElEcT"));
    assert!(keywords.contains(&"LEFT OUTER JOIN"));
}
