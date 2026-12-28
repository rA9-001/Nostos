use super::*;
use crate::test::*;
use CheckStatus::{Consider, Good, Problem, Unknown};

const ROUTER: &str = "192.168.2.1";

fn cable(link_mbps: i64) -> NetworkConnection {
    NetworkConnection {
        name: "Ethernet".into(),
        description: "Realtek PCIe GbE Family Controller".into(),
        kind: LinkKind::Wired,
        link_mbps,
        mtu: 1500,
        gateway: Some(ROUTER.into()),
        dns_servers: vec!["1.1.1.1".into()],
        power_saving_on: Some(false),
        ..Default::default()
    }
}

fn wireless(signal: i32, channel: i32) -> NetworkConnection {
    NetworkConnection {
        name: "Wi-Fi".into(),
        description: "Intel Wi-Fi 6 AX200".into(),
        kind: LinkKind::WiFi,
        link_mbps: 866,
        wifi_signal_percent: Some(signal),
        wifi_channel: Some(channel),
        power_saving_on: None,
        ..cable(0)
    }
}

fn pings(median: f64, jitter: f64, received: i32) -> Option<PingStats> {
    let some = |v| (received > 0).then_some(v);
    Some(PingStats {
        target: ROUTER.into(),
        sent: 20,
        received,
        median_ms: some(median),
        jitter_ms: some(jitter),
        worst_ms: some(median + 1.0),
    })
}

/// The server at `address`, answering in `current` ms, beside the three public ones.
fn timings(address: &str, current: f64, cloudflare: f64, google: f64) -> Option<Vec<DnsTiming>> {
    let timing = |provider: &str, address: &str, is_current, ms| DnsTiming {
        provider: provider.into(),
        address: address.into(),
        is_current,
        median_ms: Some(if is_current { current } else { ms }),
        answered: 20,
        asked: 20,
    };
    let own = provider_of(address);
    let mut list = Vec::new();
    if own.is_none() {
        list.push(timing("current", address, true, current));
    }
    for (provider, ms) in [("cloudflare", cloudflare), ("google", google), ("quad9", 16.0)] {
        let (_, addresses) = DNS_ADDRESSES.iter().find(|(p, _)| *p == provider).unwrap();
        list.push(timing(provider, addresses[0], own == Some(provider), ms));
    }
    Some(list)
}

fn tcp(auto_tuning: &str, congestion: &str) -> TcpStackFacts {
    TcpStackFacts {
        auto_tuning: Some(auto_tuning.into()),
        congestion_provider: Some(congestion.into()),
        rss: Some(true),
        legacy_values: vec![],
    }
}

fn speed_test(loaded_up_ms: f64) -> Option<SpeedTestResult> {
    Some(SpeedTestResult { down_mbps: 268.0, up_mbps: 43.0, idle_ms: 11.0, loaded_down_ms: 12.0, loaded_up_ms })
}

fn healthy() -> NetworkFacts {
    NetworkFacts {
        connection: Some(cable(1000)),
        router: pings(0.5, 0.2, 20),
        internet: pings(11.0, 0.2, 20),
        dns: timings("1.1.1.1", 11.0, 11.0, 13.0),
        path_mtu: Some(1500),
        tcp: Some(tcp("normal", "cubic")),
        speed: speed_test(20.0),
    }
}

fn check(network: NetworkFacts) -> Vec<CheckResult> {
    evaluate(&SystemFacts { network: Some(network), ..Default::default() }, DateOnly::new(2026, 12, 16))
}

#[track_caller]
fn assert_row(facts: NetworkFacts, id: &str, status: CheckStatus, outcome: &str) -> CheckResult {
    let row = only(&check(facts), id).clone();
    assert_eq!((row.status, row.outcome.as_str()), (status, outcome), "{id}");
    row
}

fn target(row: &CheckResult) -> Option<&'static str> {
    row.action.map(|a| a.target)
}

#[test]
fn a_healthy_connection_is_fine_everywhere_and_offers_nothing_to_change() {
    let results = check(healthy());
    assert!(results.iter().all(|r| r.status == Good && r.action.is_none_or(|a| a.kind != CheckActionKind::ShowTweak)));
    let expected: Vec<_> = ALWAYS.into_iter().chain(["network.adapterpower"]).collect();
    assert_eq!(ids(&results), expected);
}

#[test]
fn not_measured_is_unknown_on_every_line_and_never_no_connection() {
    let results = evaluate(&SystemFacts::default(), DateOnly::default());
    assert_eq!(ids(&results), ALWAYS);
    assert!(results.iter().all(|r| r.status == Unknown));
}

#[test]
fn settings_old_tools_leave_behind_are_each_found_and_each_has_its_fix() {
    let old = TcpStackFacts {
        rss: Some(false),
        legacy_values: vec!["TcpWindowSize".into(), "DefaultTTL".into()],
        ..tcp("restricted", "ctcp")
    };
    for (id, status, outcome, tweak, args) in [
        ("network.autotuning", Problem, "limited", "network.tcp-autotuning-normal", args!["restricted"]),
        ("network.congestion", Consider, "old", "network.congestion-cubic", args!["CTCP"]),
        ("network.rss", Consider, "off", "network.rss-on", args![]),
        ("network.legacy", Consider, "found", "network.legacy-tcp-cleanup", args![2, "TcpWindowSize, DefaultTTL"]),
    ] {
        let row = assert_row(NetworkFacts { tcp: Some(old.clone()), ..healthy() }, id, status, outcome);
        assert_eq!((row.action, row.args), (Some(fix(tweak)), args));
    }
}

#[test]
fn windows_own_congestion_control_is_fine_whatever_it_is_called() {
    for (provider, status, outcome) in
        [("default", Good, "cubic"), ("CUBIC", Good, "cubic"), ("bbr2", Consider, "bbr2")]
    {
        let facts = NetworkFacts { tcp: Some(tcp("normal", provider)), ..healthy() };
        assert_row(facts, "network.congestion", status, outcome);
    }
}

#[test]
fn a_clearly_faster_dns_server_is_offered_and_a_slightly_faster_one_is_not() {
    let slow = NetworkFacts { dns: timings(ROUTER, 60.0, 30.0, 12.0), ..healthy() };
    let row = assert_row(slow, "network.dns", Consider, "slower");
    assert_eq!(
        (target(&row), row.args),
        (Some("network.dns-google"), args!["@network.dns.router", "60", "Google", "12"])
    );

    let close = NetworkFacts { dns: timings(ROUTER, 20.0, 12.0, 13.0), ..healthy() };
    assert_eq!(assert_row(close, "network.dns", Good, "fast").action, None);
}

#[test]
fn a_dns_server_of_your_own_or_behind_a_vpn_is_left_alone_however_slow() {
    let own = NetworkFacts { dns: timings("192.168.2.5", 90.0, 11.0, 13.0), ..healthy() };
    assert_eq!(assert_row(own, "network.dns", Good, "custom").action, None);

    let vpn = NetworkFacts {
        connection: Some(NetworkConnection { vpn: Some("Mullvad".into()), ..cable(1000) }),
        dns: timings("10.64.0.1", 90.0, 11.0, 13.0),
        ..healthy()
    };
    assert_eq!(assert_row(vpn.clone(), "network.dns", Good, "vpn").action, None);
    assert_eq!(assert_row(vpn, "network.vpn", Good, "on").args, args!["Mullvad"]);

    for (address, private) in [("172.16.0.1", true), ("172.32.0.1", false), ("FD00::1", true), ("9.9.9.9", false)] {
        assert_eq!(is_private(address), private, "{address}");
    }
}

fn silent_dns() -> Option<Vec<DnsTiming>> {
    let mut list = timings(ROUTER, 11.0, 11.0, 13.0)?;
    (list[0].median_ms, list[0].answered) = (None, 0);
    Some(list)
}

#[test]
fn a_dns_server_that_does_not_answer_is_a_problem_with_the_fastest_one_as_its_fix() {
    let row = assert_row(NetworkFacts { dns: silent_dns(), ..healthy() }, "network.dns", Problem, "failing");
    assert_eq!(target(&row), Some("network.dns-cloudflare"));
}

#[test]
fn the_link_is_judged_by_its_speed_on_a_cable_and_by_signal_and_band_on_wifi() {
    for (connection, status, outcome, speed) in [
        (cable(100), Consider, "slow", "100 Mbit/s"),
        (cable(10), Consider, "slow", "10 Mbit/s"),
        (cable(1000), Good, "wired", "1 Gbit/s"),
        (cable(2500), Good, "wired", "2.5 Gbit/s"),
        (cable(0), Good, "wired", "–"),
        (wireless(80, 36), Good, "wifigood", "866 Mbit/s"),
        (wireless(80, 6), Consider, "band24", "866 Mbit/s"),
        (wireless(35, 36), Consider, "weak", "866 Mbit/s"),
    ] {
        let row =
            assert_row(NetworkFacts { connection: Some(connection), ..healthy() }, "network.link", status, outcome);
        assert_eq!(text(&row.args[1]), speed);
    }
}

#[test]
fn router_ping_gets_more_room_over_wifi_than_over_a_cable() {
    let router =
        |c, median, jitter| NetworkFacts { connection: Some(c), router: pings(median, jitter, 20), ..healthy() };
    assert_row(router(cable(1000), 8.0, 0.2), "network.router", Consider, "slow");
    assert_row(router(wireless(80, 36), 8.0, 3.0), "network.router", Good, "ok");
    assert_row(router(wireless(80, 36), 30.0, 0.2), "network.router", Consider, "slowwifi");
}

#[test]
fn lost_packets_count_more_than_slow_ones() {
    for (stats, status, outcome) in
        [(pings(1.0, 0.2, 17), Problem, "loss"), (pings(1.0, 0.2, 19), Consider, "someloss")]
    {
        assert_row(NetworkFacts { router: stats, ..healthy() }, "network.router", status, outcome);
    }
    for (stats, status, outcome) in [
        (pings(11.0, 0.2, 18), Problem, "loss"),
        (pings(11.0, 0.2, 19), Consider, "someloss"),
        (pings(20.0, 15.0, 20), Consider, "jitter"),
        (pings(0.0, 0.0, 0), Problem, "noreply"),
    ] {
        assert_row(NetworkFacts { internet: stats, ..healthy() }, "network.internet", status, outcome);
    }
}

#[test]
fn bufferbloat_is_graded_on_the_usual_scale_by_the_ping_it_adds() {
    for (loaded, added, expected) in [(13.0, 2.0, "A+"), (20.0, 9.0, "A"), (73.0, 62.0, "C"), (450.0, 439.0, "F")] {
        let result = speed_test(loaded).unwrap();
        assert_eq!((result.added_ms(), grade(result.added_ms())), (added, expected));
    }
    assert_row(NetworkFacts { speed: speed_test(73.0), ..healthy() }, "network.load", Consider, "bloat");
    assert_row(NetworkFacts { speed: speed_test(300.0), ..healthy() }, "network.load", Problem, "badbloat");
}

#[test]
fn the_speed_test_that_has_not_run_comes_right_after_what_needs_doing() {
    let results = check(NetworkFacts { speed: None, connection: Some(cable(100)), ..healthy() });
    assert_eq!((results[0].id.as_str(), results[1].id.as_str()), ("network.link", "network.load"));
    assert_eq!((results[1].status, results[1].action.unwrap().kind), (Unknown, CheckActionKind::RunTest));
}

#[test]
fn a_smaller_path_mtu_is_information_with_nothing_to_change() {
    let row = assert_row(NetworkFacts { path_mtu: Some(1492), ..healthy() }, "network.mtu", Good, "smaller");
    assert_eq!(row.action, None);
}

#[test]
fn power_saving_on_a_cable_offers_its_tweak_and_wifi_never_gets_the_line() {
    let saving = NetworkConnection { power_saving_on: Some(true), ..cable(1000) };
    let row =
        assert_row(NetworkFacts { connection: Some(saving), ..healthy() }, "network.adapterpower", Consider, "on");
    assert_eq!(target(&row), Some("network.energy-efficient-ethernet-off"));

    let wifi = check(NetworkFacts { connection: Some(wireless(80, 36)), ..healthy() });
    assert!(!ids(&wifi).contains(&"network.adapterpower"));
}

#[test]
fn every_outcome_is_worded_in_both_languages_and_whatever_is_not_fine_says_what_to_do() {
    let bad = TcpStackFacts { rss: Some(false), legacy_values: vec!["DefaultTTL".into()], ..tcp("disabled", "ctcp") };
    let on = |connection| NetworkFacts { connection: Some(connection), ..healthy() };
    let all = [
        healthy(),
        NetworkFacts::default(),
        NetworkFacts {
            tcp: Some(bad),
            speed: None,
            path_mtu: Some(1492),
            router: pings(1.0, 0.2, 19),
            internet: pings(11.0, 0.2, 19),
            dns: timings(ROUTER, 60.0, 11.0, 12.0),
            ..on(NetworkConnection { power_saving_on: Some(true), ..cable(100) })
        },
        NetworkFacts {
            router: pings(1.0, 0.2, 10),
            internet: pings(11.0, 0.2, 10),
            speed: speed_test(73.0),
            tcp: Some(tcp("experimental", "bbr2")),
            ..on(NetworkConnection { speed_duplex_forced: true, vpn: Some("Mullvad".into()), ..cable(1000) })
        },
        NetworkFacts {
            router: pings(30.0, 0.2, 20),
            internet: pings(20.0, 15.0, 20),
            speed: speed_test(300.0),
            dns: timings("192.168.2.5", 90.0, 11.0, 13.0),
            ..on(wireless(35, 6))
        },
        NetworkFacts { router: pings(0.0, 0.0, 0), internet: pings(0.0, 0.0, 0), ..on(wireless(80, 6)) },
        NetworkFacts { router: pings(8.0, 0.2, 20), internet: pings(90.0, 0.2, 20), ..on(wireless(80, 36)) },
        NetworkFacts {
            dns: timings(ROUTER, 20.0, 12.0, 13.0),
            ..on(NetworkConnection { wifi_channel: None, ..wireless(80, 36) })
        },
        NetworkFacts { router: pings(8.0, 0.2, 20), ..on(NetworkConnection { kind: LinkKind::Other, ..cable(1000) }) },
        NetworkFacts { dns: silent_dns(), ..healthy() },
    ];
    let results: Vec<_> = all.into_iter().flat_map(check).collect();
    assert_reads_well(&results, is_not_fine);
    assert_buttons_work(&results);
    assert_every_sentence_is_reached(&results, |key| key.starts_with("network."));
}
