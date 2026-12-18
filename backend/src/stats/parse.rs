//! Parsers for the replies of Minecraft commands: `list`, Paper's `tps`
//! and `mspt`, and vanilla's `tick query` (1.20.3+). The formats differ
//! between versions and forks, so each parser looks for its labels and
//! gives `None` for anything it does not understand.

use crate::players::parse_online;

/// Largest tick rate or tick time taken at face value; anything beyond is
/// a parsing accident.
const SANE_MAX: f64 = 100_000.0;

/// Reply of `list`: the online count and the names.
/// `There are 2 of a max of 20 players online: a, b`
pub fn parse_list(text: &str) -> Option<(u32, Vec<String>)> {
    let lower = text.to_ascii_lowercase();
    let at = lower.find("there are ")?;
    let count = leading_digits(&text[at + "there are ".len()..])?;
    Some((count, parse_online(text)))
}

fn leading_digits(s: &str) -> Option<u32> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().ok()
}

/// The first number in `s`, with `.` or `,` as the decimal separator
/// (a JVM with a German locale prints `2,4ms`).
fn first_number(s: &str) -> Option<f64> {
    numbers(s).next()
}

/// Every number in `s` (digits with an optional decimal part).
fn numbers(s: &str) -> impl Iterator<Item = f64> + '_ {
    let bytes = s.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < bytes.len() && !bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i + 1 < bytes.len() && matches!(bytes[i], b'.' | b',') && bytes[i + 1].is_ascii_digit() {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
        s[start..i].replace(',', ".").parse().ok()
    })
}

fn sane(v: f64) -> Option<f64> {
    (v.is_finite() && (0.0..=SANE_MAX).contains(&v)).then_some(v)
}

/// Paper and Spigot `tps`: `TPS from last 1m, 5m, 15m: 20.0, 20.0, 20.0`
/// (newer Paper starts with 5s; capped values are marked `*`). Returns the
/// shortest window, the most current one.
pub fn parse_tps(text: &str) -> Option<f64> {
    let line = text
        .lines()
        .find(|l| l.to_ascii_lowercase().contains("tps from last"))?;
    let (_, values) = line.split_once(':')?;
    sane(first_number(values)?)
}

/// Paper `mspt`: the average tick time in milliseconds.
/// ```text
/// Server tick times (avg/min/max) from last 5s, 10s, 1m:
/// ◴ 3.3/2.1/12.3, 3.1/2.0/12.3, 2.9/2.0/14.0
/// ```
/// The order inside the triples follows the label in the parentheses.
pub fn parse_mspt(text: &str) -> Option<f64> {
    let lower = text.to_ascii_lowercase();
    let at = lower.find("tick times")?;
    let rest = &text[at..];
    let avg_second = rest
        .lines()
        .next()
        .is_some_and(|h| h.to_ascii_lowercase().contains("min/avg/max"));
    // First `a/b/c` triple of numbers after the header.
    let triple = rest.split_whitespace().find_map(|token| {
        let token = token.trim_matches(',');
        let parts: Vec<f64> = token.split('/').map_while(first_number).collect();
        (token.matches('/').count() == 2 && parts.len() == 3).then_some(parts)
    })?;
    sane(triple[usize::from(avg_second)])
}

/// Vanilla `tick query` (1.20.3+): the average time per tick and the tick
/// rate, which is the target rate unless ticks take longer than it allows.
/// ```text
/// The game is running normally
/// Target tick rate: 20.0 per second.
/// Average time per tick: 2.4ms (Target: 50.0ms)
/// Percentiles: P50: 2.3ms P95: 3.6ms P99: 4.8ms, sample: 100
/// ```
/// Returns `(tps, mspt)`.
pub fn parse_tick_query(text: &str) -> Option<(f64, f64)> {
    let value_after = |label: &str| {
        text.lines().find_map(|l| {
            let at = l.to_ascii_lowercase().find(label)?;
            first_number(&l[at + label.len()..])
        })
    };
    let mspt = sane(value_after("average time per tick:")?)?;
    let target = value_after("target tick rate:")
        .and_then(sane)
        .filter(|t| *t > 0.0)
        .unwrap_or(20.0);
    let tps = if mspt > 0.0 {
        target.min(1000.0 / mspt)
    } else {
        target
    };
    Some((tps, mspt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_reply() {
        let (n, names) =
            parse_list("There are 2 of a max of 20 players online: Alex, Steve_1").expect("list");
        assert_eq!(
            (n, names),
            (2, vec!["Alex".to_string(), "Steve_1".to_string()])
        );
        assert_eq!(
            parse_list("There are 0 of a max of 20 players online: "),
            Some((0, vec![]))
        );
        // Plugins that rewrite the reply are not understood.
        assert_eq!(parse_list("Players: Alex"), None);
        assert_eq!(parse_list(""), None);
    }

    #[test]
    fn paper_tps() {
        assert_eq!(
            parse_tps("TPS from last 5s, 1m, 5m, 15m: 19.98, 20.0, 20.0, 20.0"),
            Some(19.98)
        );
        // Old format and capped values.
        assert_eq!(
            parse_tps("TPS from last 1m, 5m, 15m: *20.0, *20.0, *20.0"),
            Some(20.0)
        );
        // Further lines are ignored.
        assert_eq!(
            parse_tps(
                "TPS from last 1m, 5m, 15m: 17.5, 18.0, 19.0\nCurrent Memory Usage: 1234/4096 mb"
            ),
            Some(17.5)
        );
        assert_eq!(
            parse_tps("Unknown or incomplete command, see below for error"),
            None
        );
        assert_eq!(parse_tps("TPS from last 1m: n/a"), None);
    }

    #[test]
    fn paper_mspt() {
        let new = "Server tick times (avg/min/max) from last 5s, 10s, 1m:\n◴ 3.3/2.1/12.3, 3.1/2.0/12.3, 2.9/2.0/14.0";
        assert_eq!(parse_mspt(new), Some(3.3));
        let old = "Tick times (min/avg/max) from last 5s, 10s, 1m: 2.1/3.3/12.3, 2.0/3.1/12.3, 2.0/2.9/14.0";
        assert_eq!(parse_mspt(old), Some(3.3));
        // Units and decimal commas.
        assert_eq!(
            parse_mspt("Server tick times (avg/min/max): 3,5ms/2,1ms/9,9ms"),
            Some(3.5)
        );
        assert_eq!(parse_mspt("Unknown or incomplete command"), None);
    }

    #[test]
    fn vanilla_tick_query() {
        let normal = "The game is running normally\nTarget tick rate: 20.0 per second.\nAverage time per tick: 2.4ms (Target: 50.0ms)\nPercentiles: P50: 2.3ms P95: 3.6ms P99: 4.8ms, sample: 100";
        let (tps, mspt) = parse_tick_query(normal).expect("tick query");
        assert!((tps - 20.0).abs() < 1e-9 && (mspt - 2.4).abs() < 1e-9);

        // Ticks slower than the target: the rate drops.
        let lagging = "The game is running normally\nTarget tick rate: 20.0 per second.\nAverage time per tick: 100.0ms (Target: 50.0ms)";
        let (tps, mspt) = parse_tick_query(lagging).expect("lagging");
        assert!((tps - 10.0).abs() < 1e-9 && (mspt - 100.0).abs() < 1e-9);

        // Without a target line 20 is assumed; decimal comma.
        let (tps, mspt) = parse_tick_query("Average time per tick: 1,5ms").expect("comma");
        assert!((tps - 20.0).abs() < 1e-9 && (mspt - 1.5).abs() < 1e-9);

        // A raised tick rate.
        let fast = "The game is running normally\nTarget tick rate: 40.0 per second.\nAverage time per tick: 10.0ms (Target: 25.0ms)";
        assert_eq!(parse_tick_query(fast).map(|(t, _)| t.round()), Some(40.0));

        // Versions without the command.
        assert_eq!(
            parse_tick_query("Unknown or incomplete command, see below for error"),
            None
        );
        assert_eq!(parse_tick_query(""), None);
    }
}
