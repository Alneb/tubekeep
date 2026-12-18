//! Regression test on a real SponsorBlock privacy-API answer (bucket 5f6b, fetched 2026-12-07, trimmed).

#[test]
fn parses_a_real_bucket() {
    let body = include_str!("fixtures/sb-bucket-5f6b.json");
    let id: tubekeep_core::VideoId = "NrWK2j0n_cw".parse().expect("id");
    let segs = tubekeep_net::parse_sponsorblock(&id, body).expect("real answer parses");
    assert!(!segs.is_empty());
    assert!(segs.windows(2).all(|w| w[0].start_s <= w[1].start_s), "sorted");
    assert!(segs.iter().all(|s| s.end_s >= s.start_s && !s.uuid.is_empty()));
}
