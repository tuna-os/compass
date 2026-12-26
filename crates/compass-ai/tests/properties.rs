//! Properties of the parsers and the locality guard.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use compass_ai::agent::{Agent, default_agent, parse_gsettings_string};
use compass_ai::locality::{check_addresses, is_loopback, precheck};
use compass_ai::{Creativity, Endpoint, Reach, search, sse, temperature_for};
use proptest::prelude::*;

/// A streamed completion carrying `deltas`, the way llama.cpp and Ollama
/// frame it, with `\n` or `\r\n` line ends, a comment line and a role-only
/// opening chunk.
fn body(deltas: &[String], crlf: bool) -> Vec<u8> {
    let end = if crlf { "\r\n" } else { "\n" };
    let mut out = format!(": keep-alive{end}{end}");
    out.push_str(&format!(
        r#"data: {{"choices":[{{"delta":{{"role":"assistant"}}}}]}}{end}{end}"#
    ));
    for delta in deltas {
        let chunk = serde_json::json!({"choices": [{"delta": {"content": delta}}]});
        out.push_str(&format!("data: {chunk}{end}{end}"));
    }
    out.push_str(&format!("data: [DONE]{end}{end}"));
    out.into_bytes()
}

fn split(bytes: &[u8], cuts: &[usize]) -> Vec<std::io::Result<Vec<u8>>> {
    let mut cuts: Vec<usize> = cuts.iter().map(|cut| cut % (bytes.len() + 1)).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut reads = Vec::new();
    let mut start = 0;
    for cut in cuts.into_iter().chain([bytes.len()]) {
        reads.push(Ok(bytes[start..cut].to_vec()));
        start = cut;
    }
    reads
}

/// Any IPv4 address, with loopback ones a quarter of the time so both
/// sides of the rule are exercised.
fn ipv4() -> impl Strategy<Value = u32> {
    prop_oneof![
        3 => any::<u32>(),
        1 => (0u32..1 << 24).prop_map(|host| (127 << 24) | host),
    ]
}

#[test]
fn sse_ignores_a_standalone_utf8_bom() {
    assert_eq!(sse::collect(b"\xef\xbb\xbf").unwrap(), "");
}

#[test]
fn sse_preserves_deltas_after_a_leading_utf8_bom() {
    let response = b"\xef\xbb\xbfdata: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n";
    assert_eq!(sse::collect(response).unwrap(), "hi");
    let split_deltas: Result<String, _> =
        sse::deltas(split(response, &[1, 2]).into_iter()).collect();
    assert_eq!(split_deltas.unwrap(), "hi");
}

#[test]
fn sse_preserves_deltas_after_repeated_utf8_boms_across_reads() {
    for bom_count in 2..=3 {
        let mut response = Vec::new();
        for _ in 0..bom_count {
            response.extend_from_slice(b"\xef\xbb\xbf");
        }
        response.extend_from_slice(b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n");

        assert_eq!(sse::collect(&response).unwrap(), "hi");

        let cuts: Vec<_> = (1..bom_count * 3).collect();
        let split_deltas: Result<String, _> =
            sse::deltas(split(&response, &cuts).into_iter()).collect();
        assert_eq!(split_deltas.unwrap(), "hi");
    }
}

proptest! {
    /// However the body is cut into reads — inside a line, inside a `\r\n`,
    /// inside a multi-byte character — the text is the deltas joined.
    #[test]
    fn sse_deltas_do_not_depend_on_how_the_body_is_split(
        deltas in prop::collection::vec("\\PC{0,12}", 0..8),
        cuts in prop::collection::vec(any::<usize>(), 0..12),
        crlf in any::<bool>(),
    ) {
        let bytes = body(&deltas, crlf);
        let text: Result<String, _> = sse::deltas(split(&bytes, &cuts).into_iter()).collect();
        prop_assert_eq!(text.unwrap(), deltas.concat());
    }

    /// Nothing after `[DONE]` is read as part of the answer.
    #[test]
    fn sse_stops_at_done(deltas in prop::collection::vec("[a-z ]{1,6}", 0..5)) {
        let mut bytes = body(&deltas, false);
        bytes.extend_from_slice(b"data: {\"choices\":[{\"delta\":{\"content\":\"LATE\"}}]}\n\n");
        prop_assert_eq!(sse::collect(&bytes).unwrap(), deltas.concat());
    }

    /// No bytes from a server make the parser panic; it answers or errs.
    #[test]
    fn sse_never_panics_on_arbitrary_bytes(
        bytes in prop::collection::vec(any::<u8>(), 0..512),
        cuts in prop::collection::vec(any::<usize>(), 0..6),
        bom_count in 0u8..=3,
    ) {
        let _: Vec<_> = sse::deltas(split(&bytes, &cuts).into_iter()).collect();
        let mut bom_prefixed = Vec::with_capacity(usize::from(bom_count) * 3 + bytes.len());
        for _ in 0..bom_count {
            bom_prefixed.extend_from_slice(b"\xef\xbb\xbf");
        }
        bom_prefixed.extend_from_slice(&bytes);
        let _: Vec<_> = sse::deltas(split(&bom_prefixed, &cuts).into_iter()).collect();
    }

    /// Without the opt-in an IPv4 address is accepted exactly when it is in
    /// 127.0.0.0/8; with it, every address is.
    #[test]
    fn an_ipv4_address_is_local_exactly_when_it_is_loopback(raw in ipv4()) {
        let ip = Ipv4Addr::from(raw);
        let local = ip.octets()[0] == 127;
        prop_assert_eq!(check_addresses("h", [IpAddr::V4(ip)], Reach::LocalOnly).is_ok(), local);
        prop_assert!(check_addresses("h", [IpAddr::V4(ip)], Reach::RemoteAllowed).is_ok());
        let mapped = IpAddr::V6(ip.to_ipv6_mapped());
        prop_assert_eq!(is_loopback(mapped), local);
    }

    /// The only IPv6 loopback is `::1` (and the mapped IPv4 ones above).
    #[test]
    fn an_ipv6_address_is_local_exactly_when_it_is_loopback(raw in any::<u128>()) {
        let ip = Ipv6Addr::from(raw);
        let expected = ip == Ipv6Addr::LOCALHOST
            || ip.to_ipv4_mapped().is_some_and(|v4| v4.octets()[0] == 127);
        prop_assert_eq!(is_loopback(IpAddr::V6(ip)), expected);
    }

    /// A literal non-loopback endpoint is refused before any connection
    /// unless remote is allowed.
    #[test]
    fn a_non_loopback_endpoint_is_refused_without_the_opt_in(raw in ipv4(), port in 1u16..) {
        let ip = Ipv4Addr::from(raw);
        let endpoint = Endpoint::parse(&format!("http://{ip}:{port}")).unwrap();
        prop_assert_eq!(precheck(&endpoint, Reach::LocalOnly).is_ok(), ip.is_loopback());
        prop_assert!(precheck(&endpoint, Reach::RemoteAllowed).is_ok());
    }

    /// Endpoint text never panics the parser.
    #[test]
    fn endpoint_parsing_never_panics(text in "\\PC{0,40}") {
        let _ = Endpoint::parse(&text);
    }

    /// Every creativity is a temperature in `0..=2`, and a larger number never
    /// gives a lower temperature.
    #[test]
    fn temperature_is_bounded_and_monotone(a in any::<f64>(), b in any::<f64>(), level in 0u8..=10) {
        for creativity in [Creativity::Number(a), Creativity::Named(level)] {
            let t = temperature_for(creativity);
            prop_assert!((0.0..=2.0).contains(&t));
        }
        if !a.is_nan() && !b.is_nan() && a <= b {
            prop_assert!(temperature_for(Creativity::Number(a)) <= temperature_for(Creativity::Number(b)));
        }
    }

    /// Tuna's `default-agent` decides whenever its schema is installed, and
    /// only a registry id ever names an agent: anything else is no agent.
    #[test]
    fn the_default_agent_is_tunas_when_present_and_only_ever_a_known_id(
        tuna in prop::option::of("[a-z-]{0,16}"),
        own in prop::option::of("[a-z-]{0,16}"),
    ) {
        let chosen = default_agent(tuna.as_deref(), own.as_deref());
        let decider = tuna.as_deref().or(own.as_deref());
        prop_assert_eq!(chosen, decider.and_then(Agent::from_id));
        if let Some(agent) = chosen {
            prop_assert!(Agent::ALL.contains(&agent));
            prop_assert_eq!(Some(agent.id()), decider);
        }
    }

    /// A quoted `gsettings get` string comes back as what was quoted.
    #[test]
    fn gsettings_strings_round_trip(text in "[^'\n]{0,24}") {
        prop_assert_eq!(parse_gsettings_string(&format!("'{text}'\n")), Some(text));
    }

    /// Whatever the person types, AI Search's query is accepted by FTS5:
    /// searching never fails, so no input is read as query syntax.
    #[test]
    fn any_question_is_a_query_fts5_accepts(question in "\\PC{0,60}") {
        let index = search_index();
        prop_assert!(index.search(&question, 3).is_ok());
        if let Some(query) = search::match_query(&question) {
            prop_assert!(query.split(" OR ").all(|term| term.len() > 2
                && term.starts_with('"') && term.ends_with('"')
                && !term[1..term.len() - 1].contains('"')));
        }
    }

    /// Cutting a document into passages loses and repeats nothing but
    /// whitespace, and no passage is longer than the size asked for (or one
    /// character, when the size is smaller than that).
    #[test]
    fn chunks_cover_the_text_and_keep_their_size(text in "\\PC{0,400}|(\\PC{0,30}\n{1,2}){0,20}", size in 1usize..200) {
        let passages = search::chunks(&text, size);
        let squeeze = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        prop_assert_eq!(squeeze(&passages.concat()), squeeze(&text));
        for passage in &passages {
            prop_assert!(!passage.trim().is_empty());
            prop_assert!(passage.len() <= size.max(4), "{} bytes > {}", passage.len(), size);
        }
    }
}

/// An index with a few passages, one per test thread (a connection is not
/// `Sync`), kept for the life of the test binary.
fn search_index() -> &'static search::Index {
    thread_local! {
        static LOCAL: &'static search::Index = {
            let dir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
            let docs = dir.path().join("docs");
            std::fs::create_dir_all(&docs).unwrap();
            std::fs::write(docs.join("notes.md"), "The quarterly plan is due in March.\n\nOR AND NOT NEAR \"quoted\" * ^ - :").unwrap();
            let mut index = search::Index::open(&dir.path().join(search::INDEX_FILE)).unwrap();
            index.rebuild(&[docs], &[], std::time::SystemTime::now()).unwrap();
            Box::leak(Box::new(index))
        };
    }
    LOCAL.with(|index| *index)
}
