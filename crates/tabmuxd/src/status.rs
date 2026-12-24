//! Reads what programs report about themselves with OSC 7501, the Program Status Protocol:
//! <https://www.superlogical.com/rex/docs/build/program-status>
use std::collections::HashMap;
use tabmux_protocol::{Attention, AttentionReason};

/// The answer to a program that asks whether its reports are understood.
pub const REPLY: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

const REPORT: &[u8] = b"7501;";
/// OSC 133 `A`, sent by shells that mark where a new prompt starts.
const PROMPT: &[u8] = b"133;A";
/// The standard allows 4096 bytes, including the two at each end.
const MAX_COMMAND_LEN: usize = 4092;
const MAX_RECORDS: usize = 256;
const MAX_MESSAGE_CHARS: usize = 300;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

struct Record {
    state: State,
    reason: AttentionReason,
    message: Option<String>,
    since_ms: u64,
    order: u64,
}

enum Report {
    Set(State, AttentionReason, Option<String>),
    Clear,
}

/// Where the last piece of output ended. Sequences can be cut anywhere.
#[derive(Default)]
enum Scan {
    #[default]
    Text,
    Escape,
    Command,
    CommandEscape,
}

/// What a piece of output contained.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Fed {
    /// How many times the program asked for `REPLY`.
    pub asked: usize,
    pub attention_changed: bool,
    /// Also when it goes on with something else.
    pub working_changed: bool,
}

/// The reports of the programs in one terminal. A program can report for its helpers
/// too, each under an ID such as `task/a`. Its own report has an empty ID.
#[derive(Default)]
pub struct StatusTracker {
    scan: Scan,
    command: Vec<u8>,
    ignored: bool,
    records: HashMap<String, Record>,
    order: u64,
    /// The last answer of the agent. Stays when its report is dropped as seen.
    said: Option<String>,
}

impl StatusTracker {
    pub fn feed(&mut self, bytes: &[u8], now_ms: u64) -> Fed {
        let before = self.attention();
        let was_working = self.working();
        let was_doing = self.doing().map(str::to_string);
        let mut asked = 0;
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            at += 1;
            match self.scan {
                Scan::Text => match bytes[at - 1..].iter().position(|b| *b == 0x1b) {
                    Some(skipped) => {
                        at += skipped;
                        self.scan = Scan::Escape;
                    }
                    None => break,
                },
                Scan::Escape => match byte {
                    b']' => {
                        self.command.clear();
                        self.ignored = false;
                        self.scan = Scan::Command;
                    }
                    0x1b => {}
                    _ => {
                        if byte == b'c' {
                            self.records.clear();
                        }
                        self.scan = Scan::Text;
                    }
                },
                Scan::Command => match byte {
                    0x07 => {
                        self.scan = Scan::Text;
                        asked += self.run_command(now_ms);
                    }
                    0x1b => self.scan = Scan::CommandEscape,
                    0x18 | 0x1a => self.scan = Scan::Text,
                    _ if self.ignored => {}
                    _ => {
                        self.command.push(byte);
                        self.ignored = self.command.len() > MAX_COMMAND_LEN
                            || ![REPORT, PROMPT].iter().any(|start| {
                                let len = start.len().min(self.command.len());
                                self.command[..len] == start[..len]
                            });
                    }
                },
                Scan::CommandEscape if byte == b'\\' => {
                    self.scan = Scan::Text;
                    asked += self.run_command(now_ms);
                }
                Scan::CommandEscape => {
                    // Something else began before this one ended.
                    self.scan = Scan::Escape;
                    at -= 1;
                }
            }
        }
        Fed {
            asked,
            attention_changed: self.attention() != before,
            working_changed: self.working() != was_working || self.doing() != was_doing.as_deref(),
        }
    }

    /// Returns 1 if the program asked for `REPLY`.
    fn run_command(&mut self, now_ms: u64) -> usize {
        let command = std::mem::take(&mut self.command);
        if self.ignored {
            return 0;
        }
        if let Some(body) = command.strip_prefix(REPORT) {
            if body == b"?" {
                return 1;
            }
            if let Some((id, report)) = parse(body) {
                self.apply(id, report, now_ms);
            }
        } else if let Some(rest) = command.strip_prefix(PROMPT) {
            if rest.is_empty() || rest.starts_with(b";") {
                self.program_ended();
            }
        }
        0
    }

    fn apply(&mut self, id: String, report: Report, now_ms: u64) {
        if id.is_empty() {
            match &report {
                Report::Set(State::Done, _, message) => self.said = message.clone(),
                Report::Set(State::Idle, ..) => {}
                _ => self.said = None,
            }
        }
        let Report::Set(state, reason, message) = report else {
            let below = format!("{id}/");
            self.records
                .retain(|key, _| !id.is_empty() && *key != id && !key.starts_with(&below));
            return;
        };
        let old = self.records.get(&id);
        if old.is_none() && self.records.len() >= MAX_RECORDS {
            return;
        }
        let since_ms = old
            .filter(|r| r.state == state && r.reason == reason && r.message == message)
            .map_or(now_ms, |r| r.since_ms);
        self.order += 1;
        self.records.insert(
            id,
            Record {
                state,
                reason,
                message,
                since_ms,
                order: self.order,
            },
        );
    }

    pub fn attention(&self) -> Option<Attention> {
        let own = self.records.get("");
        let pick = |wanted: &[State]| {
            own.filter(|r| wanted.contains(&r.state)).or_else(|| {
                let all = self.records.values();
                all.filter(|r| wanted.contains(&r.state))
                    .max_by_key(|r| r.order)
            })
        };
        // A finished helper is no news while its agent still works.
        let busy = self.working();
        let record = pick(&[State::Blocked]).or_else(|| {
            (!busy)
                .then(|| pick(&[State::Done, State::Error]))
                .flatten()
        })?;
        Some(Attention {
            reason: record.reason,
            message: record.message.clone(),
            since_ms: record.since_ms,
        })
    }

    /// What the agent answered last, until it works again.
    pub fn said(&self) -> Option<&str> {
        self.said.as_deref()
    }

    /// Whether the agent, or a helper without one, is at work and waits for nobody.
    pub fn working(&self) -> bool {
        let at_work = |r: &Record| r.state == State::Working;
        let busy = self
            .records
            .get("")
            .map_or_else(|| self.records.values().any(at_work), at_work);
        busy && self.records.values().all(|r| r.state != State::Blocked)
    }

    /// What is being worked on, if a program said so.
    pub fn doing(&self) -> Option<&str> {
        if !self.working() {
            return None;
        }
        let at_work = self.records.values().filter(|r| r.state == State::Working);
        let own = self.records.get("");
        own.or_else(|| at_work.max_by_key(|r| r.order))?
            .message
            .as_deref()
    }

    /// The user looked at the tab. Requests stay until the program takes them back.
    pub fn mark_seen(&mut self) {
        self.records
            .retain(|_, r| !matches!(r.state, State::Done | State::Error));
    }

    /// Whether a program said something that ends with it.
    pub fn has_live(&self) -> bool {
        self.records
            .values()
            .any(|r| matches!(r.state, State::Working | State::Blocked))
    }

    /// The program is gone, so nothing waits any more. Results stay for the user to
    /// find. Returns whether that changed what the tab asks for.
    pub fn program_ended(&mut self) -> bool {
        let before = self.attention();
        self.said = None;
        self.records
            .retain(|_, r| matches!(r.state, State::Done | State::Error));
        self.attention() != before
    }
}

/// Reads `key=value` pairs. Returns None for reports the standard says to ignore.
fn parse(body: &[u8]) -> Option<(String, Report)> {
    let mut values: HashMap<&[u8], &[u8]> = HashMap::new();
    for pair in body.split(|b| *b == b':') {
        let Some(equals) = pair.iter().position(|b| *b == b'=') else {
            continue;
        };
        let (key, value) = (pair[..equals].trim_ascii(), pair[equals + 1..].trim_ascii());
        let allowed = |b: &u8| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(b);
        if key.is_empty() || !key.iter().all(u8::is_ascii_lowercase) || !value.iter().all(allowed) {
            if key == b"id" {
                // Without its ID the report would replace the agent's own.
                return None;
            }
            continue;
        }
        if key.len() > 16 {
            return None;
        }
        values.insert(key, value);
    }

    let text = |key: &str, max: usize| match values.get(key.as_bytes()) {
        Some(value) => decode_text(value, max).map(Some),
        None => Some(None),
    };
    text("title", 192)?;
    let message = text("msg", 2048)?.and_then(|m| presentable(&m));

    let id = std::str::from_utf8(values.get(&b"id"[..]).copied().unwrap_or_default()).ok()?;
    let valid_part = |part: &str| (1..=32).contains(&part.len()) && !part.contains([',', '=']);
    if id.len() > 128 || !(id.is_empty() || id.split('/').all(valid_part)) {
        return None;
    }

    let (state, reason) = match *values.get(&b"state"[..])? {
        b"clear" => return Some((id.to_string(), Report::Clear)),
        b"idle" => (State::Idle, AttentionReason::Waiting),
        b"working" => (State::Working, AttentionReason::Waiting),
        b"done" => (State::Done, AttentionReason::Finished),
        b"error" => (State::Error, AttentionReason::Error),
        b"blocked" => (
            State::Blocked,
            match values.get(&b"kind"[..]).copied() {
                Some(b"permission") => AttentionReason::Permission,
                Some(b"question") => AttentionReason::Question,
                Some(b"auth") => AttentionReason::SignIn,
                _ => AttentionReason::Waiting,
            },
        ),
        _ => return None,
    };
    Some((id.to_string(), Report::Set(state, reason, message)))
}

/// Decodes base64 holding one line of text.
fn decode_text(value: &[u8], max: usize) -> Option<String> {
    let padding = value.iter().rev().take_while(|b| **b == b'=').count();
    let digits = &value[..value.len() - padding];
    if padding > 2 || digits.len() % 4 == 1 || digits.len() * 3 / 4 > max {
        return None;
    }
    let mut bytes = Vec::with_capacity(digits.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0);
    for digit in digits {
        let six = match digit {
            b'A'..=b'Z' => digit - b'A',
            b'a'..=b'z' => digit - b'a' + 26,
            b'0'..=b'9' => digit - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(six);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

/// Shortens a message, and drops characters that could make it read as something else.
fn presentable(message: &str) -> Option<String> {
    let hidden = |c: &char| {
        matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    let clean: String = message.chars().filter(|c| !hidden(c)).collect();
    let clean = clean.trim();
    let mut short: String = clean.chars().take(MAX_MESSAGE_CHARS).collect();
    if short.len() < clean.len() {
        short.pop();
        short.push('…');
    }
    (!short.is_empty()).then_some(short)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tabmux_protocol::AttentionReason::{self, *};

    const APPROVE: &str = "msg=YXBwcm92ZSBCYXNoOiBscw=="; // approve Bash: ls

    fn report(pairs: &str) -> Vec<u8> {
        format!("\x1b]7501;{pairs}\x1b\\").into_bytes()
    }

    fn after(reports: &[&str]) -> Option<(AttentionReason, Option<String>)> {
        let mut status = StatusTracker::default();
        for pairs in reports {
            status.feed(&report(pairs), 1);
        }
        status.attention().map(|a| (a.reason, a.message))
    }

    fn reason(reports: &[&str]) -> Option<AttentionReason> {
        after(reports).map(|(reason, _)| reason)
    }

    #[test]
    fn tells_waiting_from_finished() {
        let approve = format!("state=blocked:app=claude-code:kind=permission:{APPROVE}");
        let message = Some("approve Bash: ls".to_string());
        assert_eq!(after(&[&approve]), Some((Permission, message.clone())));
        assert_eq!(
            after(&[&approve.replace("==", "")]),
            Some((Permission, message))
        );
        assert_eq!(reason(&["state=blocked:kind=question"]), Some(Question));
        assert_eq!(reason(&["state=blocked:kind=auth"]), Some(SignIn));
        assert_eq!(reason(&["state=blocked"]), Some(Waiting));
        assert_eq!(reason(&["state=blocked:kind=later"]), Some(Waiting));
        assert_eq!(reason(&["state=error"]), Some(Error));
        assert_eq!(reason(&["state=done"]), Some(Finished));
        assert_eq!(reason(&["state=idle"]), None);
        assert_eq!(reason(&["state=working:progress=40"]), None);
    }

    #[test]
    fn remembers_the_last_answer() {
        let done = "state=done:msg=TWFkZSBpdCBibHVlLg=="; // Made it blue.
        let mut status = StatusTracker::default();
        let mut said = |pairs: &str| {
            status.feed(&report(pairs), 1);
            status.mark_seen();
            status.said().map(str::to_string)
        };
        assert_eq!(said(done), Some("Made it blue.".into()));
        assert_eq!(said("state=idle"), Some("Made it blue.".into()));
        // What a helper says is no answer to the user.
        assert_eq!(
            said("id=a:state=done:msg=eA=="),
            Some("Made it blue.".into())
        );
        assert_eq!(said("state=working"), None);
        said(done);
        assert_eq!(said("state=clear"), None);
        said(done);
        assert_eq!(said("state=done"), None);
        status.feed(&report(done), 1);
        status.feed(b"\x1b]133;A\x07", 1);
        assert_eq!(status.said(), None);
    }

    #[test]
    fn tells_what_an_agent_is_doing() {
        let on_it = "state=working:msg=UnVubmluZyB0aGUgdGVzdHM="; // Running the tests
        let doing = |reports: &[&str]| {
            let mut status = StatusTracker::default();
            for pairs in reports {
                status.feed(&report(pairs), 1);
            }
            status.doing().map(str::to_string)
        };
        let text = Some("Running the tests".to_string());
        assert_eq!(doing(&[on_it]), text);
        assert_eq!(doing(&["state=working"]), None);
        assert_eq!(doing(&[on_it, "state=working"]), None);
        assert_eq!(doing(&[on_it, "state=done:msg=eA=="]), None);
        assert_eq!(doing(&[on_it, "id=a:state=blocked"]), None);
        // The agent speaks for its helpers. Without one, they speak for themselves.
        assert_eq!(doing(&[on_it, "id=a:state=working:msg=eA=="]), text);
        assert_eq!(doing(&[&format!("id=a:{on_it}")]), text);

        let mut status = StatusTracker::default();
        assert!(status.feed(&report("state=working"), 1).working_changed);
        assert!(status.feed(&report(on_it), 1).working_changed);
        assert!(!status.feed(&report(on_it), 1).working_changed);
    }

    #[test]
    fn a_report_replaces_the_one_before() {
        let approve = format!("state=blocked:kind=permission:{APPROVE}");
        assert_eq!(after(&[&approve, "state=blocked"]), Some((Waiting, None)));
        assert_eq!(reason(&[&approve, "state=working"]), None);
        assert_eq!(reason(&["state=done", "state=idle"]), None);
        assert_eq!(reason(&["state=done", "state=clear"]), None);
    }

    #[test]
    fn helpers_have_their_own_reports() {
        let blocked = "id=task/a:state=blocked:kind=question";
        assert_eq!(reason(&["state=working", blocked]), Some(Question));
        assert_eq!(reason(&["state=idle", blocked]), Some(Question));
        assert_eq!(reason(&[blocked, "id=task/a:state=clear"]), None);
        assert_eq!(reason(&[blocked, "id=task:state=clear"]), None);
        assert_eq!(reason(&[blocked, "state=clear"]), None);
        assert_eq!(reason(&[blocked, "id=tas:state=clear"]), Some(Question));
        // A finished helper is no news while its agent still works.
        assert_eq!(reason(&["state=working", "id=a:state=done"]), None);
        assert_eq!(reason(&["id=b:state=working", "id=a:state=done"]), None);
        // But an agent can finish and leave something running.
        assert_eq!(
            reason(&["state=done", "id=a:state=working"]),
            Some(Finished)
        );
        assert_eq!(reason(&["state=done", blocked]), Some(Question));
    }

    #[test]
    fn ignores_what_the_standard_says_to_ignore() {
        for bad in [
            "",
            "kind=question",
            "state=sleeping",
            "state=blocked:id=a//b",
            "state=blocked:id=a b",
            "state=blocked:msg=*", // outside the value set, so only the pair is skipped
            "state=blocked:msg=YQ=a", // broken base64
            "state=blocked:msg=YQpi", // a line break
            "state=blocked:title=YQpi", // the same in a value tabmux does not show
            "state=blocked:msg=/w==", // not UTF-8
            "state=blocked:averyveryverylong=1",
        ] {
            let want = (bad == "state=blocked:msg=*").then_some(Waiting);
            assert_eq!(reason(&[bad]), want, "{bad}");
        }
        assert_eq!(reason(&["future=1:state=done:x:=y"]), Some(Finished));
        assert_eq!(reason(&[" state = done "]), Some(Finished));
        assert_eq!(reason(&["state=done:state=error"]), Some(Error));
        // The last good report stays.
        assert_eq!(
            reason(&["state=done", "state=blocked:msg=YQpi"]),
            Some(Finished)
        );
    }

    #[test]
    fn keeps_to_the_limits() {
        let long = |n: usize| format!("state=blocked:msg={}", "YWFh".repeat(n));
        assert!(after(&[&long(682)]).is_some()); // 2046 bytes
        assert!(after(&[&long(684)]).is_none()); // 2052 bytes
        assert!(after(&[&format!("state=done:x={}", "a".repeat(5000))]).is_none());

        // Shown in a small card, and sent with every state message.
        let message = after(&[&long(682)]).unwrap().1.unwrap();
        assert!(message.chars().count() <= 300 && message.ends_with('…'));

        let mut status = StatusTracker::default();
        for n in 0..1000 {
            status.feed(&report(&format!("id=t{n}:state=idle")), 1);
        }
        status.feed(&report("id=late:state=blocked"), 1);
        assert_eq!(status.attention(), None);
        status.feed(&report("id=t5:state=blocked"), 1);
        assert!(status.attention().is_some());
    }

    #[test]
    fn hidden_characters_are_removed_from_messages() {
        // "run \u{202e}txt.exe\u{200b}"
        let (_, message) = after(&["state=blocked:msg=cnVuIOKArnR4dC5leGXigIs="]).unwrap();
        assert_eq!(message.as_deref(), Some("run txt.exe"));
    }

    #[test]
    fn reports_survive_being_cut_anywhere() {
        let mut bytes = b"\x1b[31mred\x1b[0m \x1b]0;title\x07".to_vec();
        bytes.extend(report("state=blocked:kind=question"));
        bytes.extend(b"text \xe2\x9c\xbb \x1b]7501;?\x07 more");
        for cut in 0..bytes.len() {
            let mut status = StatusTracker::default();
            let first = status.feed(&bytes[..cut], 1);
            let second = status.feed(&bytes[cut..], 1);
            assert_eq!(first.asked + second.asked, 1, "cut at {cut}");
            assert!(first.attention_changed != second.attention_changed);
            assert_eq!(status.attention().unwrap().reason, Question);
        }
    }

    #[test]
    fn other_sequences_are_not_mistaken_for_reports() {
        let mut status = StatusTracker::default();
        for bytes in [
            &b"]7501;state=done\x07"[..],
            b"\x1b]0;7501;state=done\x07",
            b"\x1b]75011;state=done\x07",
            b"\x1b]7501;state=done\x18\x07",
            b"\x1b]7501;state=done\x1b[0m\x07",
        ] {
            assert_eq!(status.feed(bytes, 1), Fed::default());
            assert_eq!(status.attention(), None);
        }
        // An unfinished sequence does not swallow the next one.
        status.feed(b"\x1b]7501;state=wor\x1b]7501;state=done\x07", 1);
        assert_eq!(status.attention().unwrap().reason, Finished);
    }

    #[test]
    fn waiting_ends_with_the_program_but_results_stay() {
        for end in [&b"\x1b]133;A\x07"[..], b"\x1b]133;A;k=i\x1b\\"] {
            let mut status = StatusTracker::default();
            status.feed(&report("state=blocked"), 1);
            assert!(status.has_live());
            assert!(status.feed(end, 1).attention_changed);
            assert_eq!(status.attention(), None);
            status.feed(&report("state=done"), 1);
            assert!(!status.feed(end, 1).attention_changed);
            assert_eq!(status.attention().unwrap().reason, Finished);
        }
        let mut status = StatusTracker::default();
        status.feed(&report("state=blocked"), 1);
        assert!(status.program_ended());
        assert!(!status.program_ended() && !status.has_live());
        // A full reset removes everything.
        status.feed(&report("state=done"), 1);
        assert!(status.feed(b"\x1bc", 1).attention_changed);
        assert_eq!(status.attention(), None);
    }

    #[test]
    fn looking_at_a_tab_clears_results_but_not_requests() {
        let mut status = StatusTracker::default();
        status.feed(&report("state=done"), 1);
        status.mark_seen();
        assert_eq!(status.attention(), None);
        status.feed(&report("state=error"), 1);
        status.mark_seen();
        assert_eq!(status.attention(), None);
        status.feed(&report("state=blocked"), 1);
        status.mark_seen();
        assert!(status.attention().is_some());
    }

    #[test]
    fn remembers_since_when_it_waits() {
        let mut status = StatusTracker::default();
        status.feed(&report("state=blocked:kind=question"), 5);
        assert!(
            !status
                .feed(&report("state=blocked:kind=question"), 9)
                .attention_changed
        );
        assert_eq!(status.attention().unwrap().since_ms, 5);
        assert!(
            status
                .feed(&report("state=blocked:kind=permission"), 9)
                .attention_changed
        );
        assert_eq!(status.attention().unwrap().since_ms, 9);
    }
}
