use super::*;
use serde_json::json;

const ID: &str = "123-abc.apps.googleusercontent.com";
const BACK: &str = "com.googleusercontent.apps.123-abc:/oauth2redirect";

fn client() -> GoogleClient {
    GoogleClient::new(ID, BACK).unwrap()
}

fn query(url: &str) -> Vec<(String, String)> {
    url::Url::parse(url).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

fn get<'a>(q: &'a [(String, String)], k: &str) -> &'a str {
    q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}"))
}

#[test]
fn only_a_native_client_and_its_own_return_address_are_taken() {
    let c = client();
    assert_eq!(c.callback_scheme(), "com.googleusercontent.apps.123-abc");
    for (id, back) in [
        // Not Google's.
        ("123-abc.example.com", "com.googleusercontent.apps.123-abc:/oauth2redirect"),
        // Another client's return address.
        (ID, "com.googleusercontent.apps.999:/oauth2redirect"),
        (ID, "https://evil.example/oauth2redirect"),
        (ID, "com.googleusercontent.apps.123-abc:/elsewhere"),
        ("", BACK),
        ("a b.apps.googleusercontent.com", "com.googleusercontent.apps.a b:/oauth2redirect"),
        ("x?y=1.apps.googleusercontent.com", "com.googleusercontent.apps.x?y=1:/oauth2redirect"),
    ] {
        assert!(GoogleClient::new(id, back).is_none(), "{id} {back}");
    }
}

#[test]
fn the_providers_answer_is_read_strictly_and_anything_odd_offers_nothing() {
    let p = Providers::from_json(&json!({ "google": { "client_id": ID, "redirect_uri": BACK }, "apple": true }));
    assert_eq!(p.google, Some(client()));
    assert!(p.apple);
    for v in [
        json!({ "google": null, "apple": false }),
        json!({ "google": { "client_id": ID, "redirect_uri": "https://evil.example/" } }),
        json!({ "google": { "client_id": ID } }),
        json!({ "google": "yes" }),
        json!([]),
    ] {
        let p = Providers::from_json(&v);
        assert_eq!(p.google, None, "{v}");
        assert!(!p.apple, "{v}");
    }
    assert_eq!(Providers::none(), Providers { google: None, apple: false });
}

#[test]
fn each_request_is_new_and_its_challenge_is_the_s256_of_its_verifier() {
    let a = Request::new().unwrap();
    let b = Request::new().unwrap();
    assert_ne!(a.verifier, b.verifier);
    assert_ne!(a.state, b.state);
    assert_ne!(a.nonce, b.nonce);
    for s in [&a.verifier, &a.state, &a.nonce] {
        // RFC 7636: 43 to 128 unreserved characters.
        assert!(s.len() >= 43 && s.len() <= 128, "{s}");
        assert!(s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'), "{s}");
    }
    // RFC 7636 appendix B.
    let known = Request { verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into(), state: "s".into(), nonce: "n".into() };
    assert_eq!(known.challenge(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    // Never printed.
    let shown = format!("{a:?}");
    assert!(!shown.contains(&a.verifier) && !shown.contains(&a.nonce) && !shown.contains(&a.state), "{shown}");
}

#[test]
fn googles_address_asks_for_a_code_with_pkce_state_and_nonce() {
    let r = Request::new().unwrap();
    let url = r.authorize_url(&client());
    assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"), "{url}");
    let q = query(&url);
    assert_eq!(get(&q, "client_id"), ID);
    assert_eq!(get(&q, "redirect_uri"), BACK);
    assert_eq!(get(&q, "response_type"), "code");
    assert_eq!(get(&q, "scope"), "openid email");
    assert_eq!(get(&q, "code_challenge"), r.challenge());
    assert_eq!(get(&q, "code_challenge_method"), "S256");
    assert_eq!(get(&q, "state"), r.state);
    assert_eq!(get(&q, "nonce"), r.nonce);
    // The verifier itself never goes to the browser.
    assert!(!url.contains(&r.verifier));
}

#[test]
fn the_return_gives_the_code_only_with_this_requests_state_at_this_clients_address() {
    let (c, r) = (client(), Request::new().unwrap());
    let st = r.state.clone();
    let back = |q: &str| format!("{BACK}?{q}");
    assert_eq!(r.code_from(&c, &back(&format!("state={st}&code=4%2F0Ab_xyz&scope=email"))), Ok("4/0Ab_xyz".to_string()));
    assert_eq!(r.code_from(&c, &back(&format!("error=access_denied&state={st}"))), Err(Returned::Cancelled));
    assert_eq!(r.code_from(&c, &back(&format!("error=server_error&state={st}"))), Err(Returned::Refused("server_error".into())));
    // Another request's answer, or none.
    assert_eq!(r.code_from(&c, &back("state=other&code=abc")), Err(Returned::Bad));
    assert_eq!(r.code_from(&c, &back("code=abc")), Err(Returned::Bad));
    // No code, an empty one, one too long or with odd characters.
    assert_eq!(r.code_from(&c, &back(&format!("state={st}"))), Err(Returned::Bad));
    assert_eq!(r.code_from(&c, &back(&format!("state={st}&code="))), Err(Returned::Bad));
    let long = "a".repeat(4097);
    assert_eq!(r.code_from(&c, &back(&format!("state={st}&code={long}"))), Err(Returned::Bad));
    assert_eq!(r.code_from(&c, &back(&format!("state={st}&code=a%0Ab"))), Err(Returned::Bad));
    // Somewhere else than the return address.
    assert_eq!(r.code_from(&c, &format!("https://evil.example/oauth2redirect?state={st}&code=abc")), Err(Returned::Bad));
    assert_eq!(r.code_from(&c, &format!("com.googleusercontent.apps.999:/oauth2redirect?state={st}&code=abc")), Err(Returned::Bad));
    assert_eq!(r.code_from(&c, "not a url"), Err(Returned::Bad));
    // A second code: refused, not guessed.
    assert_eq!(r.code_from(&c, &back(&format!("state={st}&code=a&code=b"))), Err(Returned::Bad));
}
