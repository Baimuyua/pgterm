use pgterm::output::{Format, Table};

fn format(name: &str) -> Format<'_> {
    Format {
        name,
        null: "<null>",
        tuples: false,
        expanded: false,
        terminal_width: None,
        max_field_width: Some(500),
        integer_format: "",
        float_format: "",
        date_formats: &[],
    }
}

#[test]
fn psql_and_plain_use_display_width() {
    let table = Table {
        headers: vec!["value".into()],
        rows: vec![vec![Some("1".into())]],
        ..Default::default()
    };
    assert_eq!(
        format("psql").render(&table, ""),
        "+-------+\n| value |\n|-------|\n| 1     |\n+-------+"
    );
    let table = Table {
        rows: vec![
            vec![Some("上海🙂".into()), None],
            vec![Some("x\ny".into()), Some("1".into())],
        ],
        status: "SELECT 2".into(),
        ..Default::default()
    };
    let tuples = Format {
        tuples: true,
        ..format("psql")
    };
    assert_eq!(tuples.render(&table, ""), "上海🙂  <null>\nx       1\ny");
}

#[test]
fn csv_quotes_and_preserves_embedded_line_breaks() {
    let table = Table {
        headers: vec!["a".into(), "b".into(), "c".into()],
        rows: vec![
            vec![Some("a,\"b\"".into()), Some("x\ny".into()), None],
            vec![
                Some("one".into()),
                Some("two\tthree".into()),
                Some("".into()),
            ],
        ],
        ..Default::default()
    };
    let quoted = r#""a,""b""""#;
    assert_eq!(
        format("csv-noheader").render(&table, ""),
        format!("{quoted},\"x\ny\",<null>\none,two\tthree,")
    );
    assert_eq!(
        format("tsv").render(&table, ""),
        format!("a\tb\tc\n{quoted}\t\"x\ny\"\t<null>\none\t\"two\tthree\"\t")
    );
}

#[test]
fn json_keeps_raw_types_and_escapes_keys_and_supplementary_characters() {
    let table = Table {
        headers: ["值", "active", "float", "n", "text"]
            .map(String::from)
            .into(),
        types: vec![23, 16, 701, 25, 25],
        rows: vec![vec![
            Some("12345".into()),
            Some("True".into()),
            Some("NaN".into()),
            None,
            Some("🙂\n".into()),
        ]],
        ..Default::default()
    };
    let json = Format {
        max_field_width: Some(2),
        integer_format: ",d",
        ..format("jsonl_escaped")
    };
    assert_eq!(
        json.render(&table, ""),
        r#"{"\u503c":12345,"active":true,"float":"NaN","n":null,"text":"\ud83d\ude42\n"}"#
    );
}

#[test]
fn narrow_table_switches_to_formatted_vertical_rows() {
    let table = Table {
        title: "订单".into(),
        headers: vec!["id".into(), "名".into()],
        types: vec![23, 25],
        rows: vec![vec![Some("1234".into()), Some("上海🙂\nx".into())]],
        status: "SELECT 1".into(),
    };
    let fmt = Format {
        terminal_width: Some(8),
        integer_format: ",d",
        max_field_width: Some(5),
        ..format("psql")
    };
    assert_eq!(
        fmt.render(&table, ""),
        "订单\n-[ RECORD 1 ]-------------------------\nid | 1,234\n名 | 上海🙂\n   | x\nSELECT 1"
    );
    let narrow = Format {
        max_field_width: Some(4),
        ..fmt
    };
    assert!(narrow.render(&table, "").contains("名 | 上..."));
}
