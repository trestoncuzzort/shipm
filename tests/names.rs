use shipm::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};

const OLD: &str = "int f(int a) { return a; }\n";
const NEW: &str = "int f(int a) { return a + 1; }\n";

/// The tag's digits, read off a name it was applied to.
fn digits(tag: &Tag) -> String {
    tag.apply("shipm_x").strip_prefix("shipm_").unwrap().strip_suffix("_x").unwrap().to_string()
}

#[test]
fn every_harness_name_gets_the_tag() {
    let tag = Tag::of(&[OLD, NEW]);
    let d = digits(&tag);
    assert_eq!(d.len(), 32);
    assert!(d.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(tag.apply(OLD_SUFFIX), format!("__shipm_{d}_old"));
    assert_eq!(tag.apply(NEW_SUFFIX), format!("__shipm_{d}_new"));
    assert_eq!(
        tag.apply("SHIPM_CHECK(f__shipm_old(shipm_in_0) == 0, \"shipm.return\");"),
        format!("SHIPM_CHECK(f__shipm_{d}_old(shipm_{d}_in_0) == 0, \"shipm_{d}.return\");")
    );
}

#[test]
fn text_without_harness_names_stays_as_it_is() {
    let tag = Tag::of(&[OLD, NEW]);
    let text = "#include \"harness_runtime.h\"\n/* shipm: differential harness */\nint shipment;\n";
    assert_eq!(tag.apply(text), text);
}

#[test]
fn remove_undoes_apply() {
    let tag = Tag::of(&[OLD, NEW]);
    let text = "int shipm_side; f__shipm_old(shipm_buf_1_old); \"shipm.param.buf\" /* shipm: x */";
    assert_ne!(tag.apply(text), text);
    assert_eq!(tag.remove(&tag.apply(text)), text);
    let other = Tag::of(&[NEW, OLD]);
    assert_eq!(other.remove(&tag.apply(text)), tag.apply(text), "another check's tag is no harness name here");
}

#[test]
fn the_tag_depends_on_every_text_and_on_nothing_else() {
    let tag = Tag::of(&[OLD, NEW]);
    assert_eq!(Tag::of(&[OLD, NEW]), tag);
    assert_ne!(Tag::of(&[OLD, OLD]), tag);
    assert_ne!(Tag::of(&[NEW, OLD]), tag);
    assert_ne!(Tag::of(&["ab", "c"]), Tag::of(&["a", "bc"]));
    // Known digits: a tag that changes between releases changes nothing a
    // receipt holds, but should never change by accident.
    assert_eq!(digits(&Tag::of(&[])), "425ad35bd308d058e233813e6cfc253e");
}

#[test]
fn code_that_names_a_tag_gets_another_one() {
    let mut text = String::from("extern int shipm_side __attribute__((weak));\n");
    for _ in 0..50 {
        let guess = digits(&Tag::of(&[&text]));
        text.push_str(&format!("extern int shipm_{guess}_side __attribute__((weak));\n"));
        assert!(!text.contains(&digits(&Tag::of(&[&text]))));
    }
}
