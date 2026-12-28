//! Tokens and money as the writer reads them: the line under a reply, and the
//! figures in Settings. A cost OpenRouter didn't give is said to be unknown,
//! never shown as nothing; what a Claude or ChatGPT plan covers has none.

use memoire_ai::Usage;

pub fn tokens(n: u64) -> String {
    let scaled = |unit: f64, name: &str| {
        let n = n as f64 / unit;
        let places = usize::from(n < 99.95);
        format!("{n:.places$}{name}")
    };
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => scaled(1e3, "k"),
        _ => scaled(1e6, "M"),
    }
}

fn dollars(cost: f64, places: usize) -> String {
    let least = 0.1_f64.powi(places as i32);
    if cost > 0. && cost < least {
        format!("<${least:.places$}")
    } else {
        format!("${cost:.places$}")
    }
}

pub fn cost(usage: &Usage, places: usize) -> String {
    if usage.planned > 0 && usage.planned == usage.calls {
        return "on your plan".into();
    }
    match usage.unpriced {
        0 => dollars(usage.cost, places),
        n if n + usage.planned >= usage.calls || usage.cost == 0. => "cost unknown".into(),
        _ => format!("at least {}", dollars(usage.cost, places)),
    }
}

pub fn line(usage: &Usage) -> String {
    let unit = if usage.tokens() == 1 {
        "token"
    } else {
        "tokens"
    };
    format!("{} {unit} · {}", tokens(usage.tokens()), cost(usage, 3))
}

pub fn detail(usage: &Usage) -> String {
    let part = |n: u64, what: &str| match n {
        0 => String::new(),
        n => format!(" ({} {what})", tokens(n)),
    };
    format!(
        "{} in{} · {} out{}",
        tokens(usage.input),
        part(usage.cached, "cached"),
        tokens(usage.output),
        part(usage.reasoning, "thinking"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn used(cost: f64, calls: u64, unpriced: u64) -> Usage {
        Usage {
            calls,
            unpriced,
            cost,
            input: 48_000,
            output: 200,
            ..Usage::default()
        }
    }

    #[test]
    fn tokens_are_short() {
        let shown = [999, 1_000, 48_240, 99_960, 716_000, 999_600, 2_100_000].map(tokens);
        assert_eq!(
            shown,
            ["999", "1.0k", "48.2k", "100k", "716k", "1.0M", "2.1M"]
        );
    }

    #[test]
    fn an_unknown_cost_is_never_nothing() {
        assert_eq!(line(&used(0.0212, 2, 0)), "48.2k tokens · $0.021");
        assert_eq!(cost(&used(0.0002, 1, 0), 3), "<$0.001");
        assert_eq!(cost(&used(0., 1, 0), 2), "$0.00");
        assert_eq!(cost(&used(0., 1, 1), 2), "cost unknown");
        assert_eq!(cost(&used(0.5, 3, 1), 2), "at least $0.50");
        let planned = |cost, calls, unpriced, planned| Usage {
            planned,
            ..used(cost, calls, unpriced)
        };
        assert_eq!(cost(&planned(0., 2, 0, 2), 2), "on your plan");
        assert_eq!(cost(&planned(0.5, 3, 0, 2), 2), "$0.50");
        assert_eq!(cost(&planned(0., 3, 1, 2), 2), "cost unknown");
    }

    #[test]
    fn the_detail_leaves_out_what_there_was_none_of() {
        let mut usage = used(0., 1, 0);
        assert_eq!(detail(&usage), "48.0k in · 200 out");
        usage.cached = 1_500;
        assert_eq!(detail(&usage), "48.0k in (1.5k cached) · 200 out");
    }
}
