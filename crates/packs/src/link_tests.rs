use super::*;

const ID: &str = "pk_0123456789abcdef0123456789abcdef";

#[test]
fn a_pack_link_is_the_scheme_and_the_id() {
    assert_eq!(pack_link(ID), format!("robora://pack/{ID}"));
    assert_eq!(pack_from_link(&pack_link(ID)).as_deref(), Some(ID));
    // The scheme is case-blind, as macOS treats it; nothing else is.
    assert_eq!(pack_from_link(&format!("ROBORA://pack/{ID}")).as_deref(), Some(ID));
    // A trailing slash, as some apps add one.
    assert_eq!(pack_from_link(&format!("robora://pack/{ID}/")).as_deref(), Some(ID));
}

#[test]
fn anything_but_a_well_formed_pack_id_is_no_pack() {
    let long = format!("robora://pack/{ID}{}", "a".repeat(4000));
    let bad = [
        // The id: format and length.
        "robora://pack/".to_string(),
        "robora://pack/pk_".to_string(),
        format!("robora://pack/{}", &ID[..34]),
        format!("robora://pack/{ID}0"),
        format!("robora://pack/{}", ID.to_uppercase()),
        format!("robora://pack/PK_{}", &ID[3..]),
        format!("robora://pack/pk_{}", ID[3..].to_uppercase()),
        format!("robora://pack/xx_{}", &ID[3..]),
        format!("robora://pack/pk_{}", "g".repeat(32)),
        "robora://pack/..".to_string(),
        "robora://pack/pk_%2e%2e%2f%2e%2e".to_string(),
        format!("robora://pack/{}%30", &ID[..34]),
        format!("robora://pack/{ID}%00"),
        format!("robora://pack/{ID}\n"),
        format!("robora://pack/ {ID}"),
        long,
        // Anything more, or other than, the one id.
        format!("robora://pack/{ID}/more"),
        format!("robora://pack/{ID}?v=1"),
        format!("robora://pack/{ID}#x"),
        format!("robora://pack//{ID}"),
        format!("robora://note/{ID}"),
        format!("robora://user@pack/{ID}"),
        format!("robora://pack:80/{ID}"),
        format!("robora:pack/{ID}"),
        format!("robora:/pack/{ID}"),
        // Another scheme.
        format!("https://packs.example.org/p/{ID}"),
        format!("roboraa://pack/{ID}"),
        format!("file:///pack/{ID}"),
        String::new(),
    ];
    for b in &bad {
        assert_eq!(pack_from_link(b), None, "{b:?}");
    }
}
