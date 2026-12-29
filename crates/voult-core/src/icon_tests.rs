use super::*;

fn part(kind: &[u8], data: &[u8]) -> Vec<u8> {
    let len = u32::try_from(data.len()).unwrap().to_be_bytes();
    [&len, kind, data, &[0; 4]].concat()
}

fn header(width: u32, height: u32, tail: [u8; 5]) -> Vec<u8> {
    let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
    part(b"IHDR", &[size, tail.to_vec()].concat())
}

fn png(parts: &[Vec<u8>]) -> Vec<u8> {
    [SIGNATURE.to_vec(), parts.concat()].concat()
}

fn good() -> Vec<Vec<u8>> {
    vec![
        header(32, 32, [8, 6, 0, 0, 0]),
        part(b"IDAT", &[1, 2, 3]),
        part(b"IEND", &[]),
    ]
}

fn taken(png: &[u8]) -> bool {
    decode(&STANDARD.encode(png)).is_some_and(|out| out == png)
}

#[test]
fn takes_a_plain_png() {
    assert!(taken(&png(&good())));
    let mut parts = good();
    parts.insert(1, part(b"sRGB", &[0]));
    parts.insert(2, part(b"IDAT", &[]));
    assert!(taken(&png(&parts)));
}

#[test]
fn refuses_everything_else() {
    let with = |at: usize, new: Vec<u8>| {
        let mut parts = good();
        parts.insert(at, new);
        png(&parts)
    };
    let headed = |head: Vec<u8>| png(&[vec![head], good()[1..].to_vec()].concat());
    let whole = png(&good());
    let bad: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        ("svg", b"<svg onload='x'/>".to_vec()),
        ("too wide", headed(header(33, 32, [8, 6, 0, 0, 0]))),
        ("huge", headed(header(u32::MAX, u32::MAX, [8, 6, 0, 0, 0]))),
        ("16 bits", headed(header(32, 32, [16, 6, 0, 0, 0]))),
        ("palette", headed(header(32, 32, [8, 3, 0, 0, 0]))),
        ("interlaced", headed(header(32, 32, [8, 6, 0, 0, 1]))),
        ("two headers", with(1, header(32, 32, [8, 6, 0, 0, 0]))),
        ("no header", png(&good()[1..])),
        ("no pixels", png(&[good()[0].clone(), good()[2].clone()])),
        ("compressed text", with(1, part(b"zTXt", &[0]))),
        ("compressed profile", with(1, part(b"iCCP", &[0]))),
        ("animated", with(1, part(b"acTL", &[0; 8]))),
        ("long harmless chunk", with(1, part(b"gAMA", &[0; 33]))),
        ("something after the end", [whole.clone(), vec![0]].concat()),
        ("too large", with(1, part(b"IDAT", &[0; MAX_ICON]))),
        // A length far past the end must not be believed.
        ("lying length", [SIGNATURE, &[0xff; 12]].concat()),
    ];
    for (what, bytes) in bad {
        assert!(!taken(&bytes), "{what}");
    }
    for end in 0..whole.len() {
        assert!(!taken(&whole[..end]), "cut at {end}");
    }
    assert_eq!(decode("not base64!"), None);
    assert_eq!(decode(&"A".repeat(1 << 20)), None);
}

#[test]
fn an_icon_is_kept_under_its_canonical_origin() {
    let icon = STANDARD.encode(png(&good()));
    let Some(Op::VaultSet { key, value }) = set("https://Shop.Example:443/login", icon.clone())
    else {
        panic!("a good icon was refused");
    };
    assert_eq!(key, "icon/https://shop.example");
    assert!(set("ftp://shop.example", icon.clone()).is_none());
    assert!(set("https://shop.example", "AA==".into()).is_none());

    let mut state = State::default();
    state.settings.insert(key, value);
    assert_eq!(state.icon("https://shop.example"), Some(icon.as_str()));
    assert_eq!(state.icon("https://other.example"), None);
    // What another computer wrote is checked again when it is read.
    for bad in [Value::Text("AA==".into()), Value::Empty] {
        state
            .settings
            .insert(super::key("https://shop.example"), bad);
        assert_eq!(state.icon("https://shop.example"), None);
    }
}
