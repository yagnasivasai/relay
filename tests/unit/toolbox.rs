use super::{
    calculators::{Cron, Subnet},
    network::{Request, diagnostic_args},
};
use time::{Date, Month, Time};

#[test]
fn toolbox_subnet_calculator_reports_bounds_and_splits() {
    let subnet = Subnet::parse("192.168.1.92/255.255.255.0").unwrap();
    let result = subnet.describe("192.168.2.1", "/26").unwrap();
    for expected in [
        "192.168.1.0/24",
        "192.168.1.1",
        "192.168.1.254",
        "192.168.1.255",
        "Usable hosts  254",
        "192.168.2.1 is outside",
        "192.168.1.192/26",
    ] {
        assert!(result.contains(expected), "{result}");
    }
    let link = Subnet::parse("192.0.2.0/31")
        .unwrap()
        .describe("192.0.2.1", "")
        .unwrap();
    assert!(link.contains("Usable hosts  2"));
    assert!(link.contains("192.0.2.1 is inside"));
    assert!(Subnet::parse("192.0.2.1/33").is_err());
    assert!(Subnet::parse("192.0.2.1/255.0.255.0").is_err());
    assert!(
        Subnet::parse("192.0.2.1/0")
            .unwrap()
            .describe("", "32")
            .is_err()
    );
}

#[test]
fn toolbox_cron_previews_valid_dates_and_day_matching() {
    let after = Date::from_calendar_date(2025, Month::January, 31)
        .unwrap()
        .with_time(Time::from_hms(0, 0, 0).unwrap())
        .assume_utc();
    let next = Cron::parse("0 9 29 2 *").unwrap().unwrap().next(after, 1);
    assert_eq!(
        next[0].date(),
        Date::from_calendar_date(2028, Month::February, 29).unwrap()
    );
    let next = Cron::parse("0 3 1 * 7").unwrap().unwrap().next(after, 2);
    assert_eq!(next[0].day(), 1);
    assert_eq!(next[1].day(), 2);
    assert!(Cron::parse("@reboot").unwrap().is_none());
    assert!(Cron::parse("*/0 * * * *").is_err());
    assert!(Cron::parse("0 25 * * *").is_err());
}

#[test]
fn toolbox_diagnostics_accept_only_one_host_argument() {
    assert_eq!(
        diagnostic_args("example.test", false).unwrap(),
        ["-n", "4", "-w", "1500", "example.test"]
    );
    assert_eq!(diagnostic_args("::1", true).unwrap().last().unwrap(), "::1");
    for input in [
        "-n",
        "host & echo hi",
        "host\n-other",
        "http://example.test",
        "host.other/24",
    ] {
        assert!(diagnostic_args(input, false).is_err(), "{input}");
    }
}

#[test]
fn toolbox_http_request_restricts_protocol_and_quotes_user_data() {
    let request = Request::new(
        "POST",
        "https://example.test/resource",
        "Content-Type: application/json",
        "@file\n\"quoted\"",
        false,
    )
    .unwrap();
    let config = request.config();
    assert!(config.contains("proto = \"=http,https\""));
    assert!(config.contains(r#"data-raw = "@file\n\"quoted\"""#));
    let redirect = Request::new("GET", "https://example.test", "", "", true)
        .unwrap()
        .config();
    assert!(redirect.contains("proto-redir = \"=https\""));
    assert!(Request::new("GET", "https://example.test", "X-Api-Key: test", "", true).is_err());
    assert!(Request::new("GET", "file:///tmp/test", "", "", false).is_err());
    assert!(Request::new("GET", "https://user:secret@example.test", "", "", false).is_err());
    assert!(
        Request::new(
            "GET",
            "https://example.test",
            "Invalid Header: test",
            "",
            false
        )
        .is_err()
    );
}
