use super::env::{Document, Field};

#[test]
fn edits_preserve_other_lines_and_literal_values() {
    let source = "# header\r\n\r\n\tA=\"$HOME/a=b\"\r\nA=second # literal\nEMPTY=";
    let mut doc = Document::parse(source).unwrap();
    assert_eq!(doc.render(), source);
    assert!(doc.errors().is_empty());
    doc.edit(2, Field::Value, "'$HOME/new'".into());
    doc.remove(3);
    let next = doc.next_index();
    doc.edit(next, Field::Name, "PORT".into());
    assert_eq!(
        doc.render(),
        "# header\r\n\r\n\tA='$HOME/new'\r\nEMPTY=\r\nPORT=\r\n"
    );
    doc.edit(next, Field::Name, String::new());
    assert_eq!(doc.render(), "# header\r\n\r\n\tA='$HOME/new'\r\nEMPTY=");
}

#[test]
fn ambiguous_lines_cannot_be_edited() {
    for source in [
        "A=1\nB='first\nsecond'\n",
        "A=1\nB=first\\\nC=second",
        "A=1\nsource other",
        "A=1\nB=$(\nC=end)",
        "A=1\nB=${name:-\nC=end}",
        "A=1\nB=x\0",
    ] {
        assert_eq!(Document::parse(source).err(), Some(2));
    }
}

#[test]
fn only_new_duplicates_and_invalid_entries_block_save() {
    let mut doc = Document::parse("A=1\nA=2\n").unwrap();
    doc.edit(1, Field::Value, String::new());
    assert!(doc.errors().is_empty());
    let row = doc.next_index();
    doc.edit(row, Field::Value, "x".into());
    assert_eq!(doc.errors()[&row], "external-invalid-name");
    doc.edit(row, Field::Name, "A".into());
    assert_eq!(doc.errors()[&row], "external-duplicate");
    doc.edit(row, Field::Name, "B".into());
    doc.edit(row, Field::Value, "x\ny".into());
    assert_eq!(doc.errors()[&row], "external-invalid-value");
    doc.edit(row, Field::Value, String::new());
    assert!(doc.errors().is_empty());
}
