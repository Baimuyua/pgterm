use pgterm_sql_analysis::meta::{
    ColumnMetadata, ForeignKey, FunctionMetadata, FunctionRow, MissingArgumentNames, parse_defaults,
};
use std::collections::HashSet;

fn row() -> FunctionRow {
    FunctionRow {
        schema_name: "public".into(),
        func_name: "客户".into(),
        arg_names: Some(["a", "b", "c", "d", "e"].map(String::from).to_vec()),
        arg_modes: Some(["i", "o", "b", "t", "v"].map(String::from).to_vec()),
        return_type: "  record\u{1f}".into(),
        arg_defaults: Some("'x,y',  42".into()),
        ..FunctionRow::default()
    }
}

#[test]
fn defaults_preserve_text_and_empty_expressions() {
    assert_eq!(parse_defaults(None).count(), 0);
    assert_eq!(parse_defaults(Some("")).count(), 0);
    for (sql, expected) in [
        ("  ", vec![""]),
        (" ,,  a , ", vec!["", "", "a ", ""]),
        (
            "\ttext,  'a,b', \"c,d\"",
            vec!["\ttext", "'a,b'", "\"c,d\""],
        ),
        ("'😀,名''e', 2", vec!["'😀,名''e'", "2"]),
        ("'unclosed,a", vec!["'unclosed,a"]),
        ("f(1, 2), $$a,b$$", vec!["f(1", "2)", "$$a", "b$$"]),
    ] {
        assert_eq!(parse_defaults(Some(sql)).collect::<Vec<_>>(), expected);
    }
}

#[test]
fn modes_select_arguments_and_fields_independently() {
    let meta = FunctionMetadata::from(row());
    assert_eq!(meta.return_type, "record");
    assert!(meta.is_public && !meta.is_extension);
    assert_eq!(meta.has_variadic(), Some(true));
    assert_eq!(meta.arg_types, Some(vec![None; 5]));
    let args = meta.args();
    assert_eq!(
        args.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["a", "c", "e"]
    );
    assert!(!args[0].has_default);
    assert_eq!(args[1].default.as_deref(), Some("'x,y'"));
    assert_eq!(args[2].default.as_deref(), Some("42"));
    let fields = meta.fields().unwrap();
    assert_eq!(
        fields.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["b", "c", "d"]
    );
    assert!(fields.iter().all(|c| !c.has_default));
}

#[test]
fn legacy_signatures_and_missing_output_names() {
    let mut input = row();
    input.arg_modes = Some(Vec::new());
    input.arg_types = Some(vec![Some("int".into())]);
    let meta = FunctionMetadata::from(input.clone());
    assert_eq!(meta.has_variadic(), None);
    assert_eq!(meta.args().len(), 1);
    assert_eq!(meta.args()[0].default.as_deref(), Some("42"));
    assert_eq!(
        meta.fields(),
        Ok(vec![ColumnMetadata::new("客户", Some("record".into()))])
    );
    input.arg_names = None;
    input.arg_modes = Some(vec!["o".into()]);
    assert_eq!(
        FunctionMetadata::from(input.clone()).fields(),
        Err(MissingArgumentNames)
    );
    input.return_type = "  vOiD ".into();
    assert_eq!(FunctionMetadata::from(input).fields(), Ok(vec![]));
}

#[test]
fn normalized_signatures_are_valid_cache_keys() {
    let mut input = row();
    let mut cached = HashSet::from([FunctionMetadata::from(input.clone())]);
    input.is_extension = Some(false);
    input.return_type = "record".into();
    assert!(!cached.insert(FunctionMetadata::from(input.clone())));
    input.func_name = "another".into();
    assert!(cached.insert(FunctionMetadata::from(input)));
}

#[test]
fn columns_own_their_foreign_keys_and_distinguish_null_defaults() {
    let mut child = ColumnMetadata::new("parent_id", Some("int".into()));
    let parent = ColumnMetadata::new("id", Some("int".into()));
    child.has_default = true;
    child.foreignkeys.push(ForeignKey {
        parentschema: "public".into(),
        parenttable: "p".into(),
        parentcolumn: parent.name.clone(),
        childschema: "public".into(),
        childtable: "c".into(),
        childcolumn: child.name.clone(),
    });
    assert!(parent.foreignkeys.is_empty());
    assert_eq!(child.foreignkeys[0].parentcolumn, "id");
    assert_eq!(child.default, None);
    assert!(child.has_default);
}
