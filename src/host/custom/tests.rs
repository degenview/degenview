use super::*;
use crate::service::custom::tests::Scratch;

#[test]
fn a_file_is_looked_at_whole_or_in_part() {
    let file = Scratch::new("time,price\n2024-03-05,1\n");
    let (path, found) = look_at(file.path()).unwrap().unwrap();
    assert_eq!(path, file.path());
    assert_eq!(found.columns, ["time", "price"]);

    // A document longer than the sample is read whole.
    let rows: Vec<String> = (0..60_000)
        .map(|n| format!("{{\"t\":{},\"price\":1}}", 1_700_000_000 + n))
        .collect();
    file.write(&format!("[{}]", rows.join(",\n ")));
    let (_, found) = look_at(file.path()).unwrap().unwrap();
    // The keys of a JSON object come in alphabetical order.
    assert_eq!(found.columns, ["price", "t"]);

    file.write("");
    assert!(look_at(file.path()).is_err());
}
