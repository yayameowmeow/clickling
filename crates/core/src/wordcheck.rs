// SPDX-License-Identifier: GPL-3.0-or-later
//! Author-credit checks used on import/export: a small slur/profanity filter
//! for the creator's name/memo, and an allow-list of profile-link sites.
//! Kept identical to BUG Clicker so imports produce the same results.

use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

const WORD_EN: &[&str] = &["cunt", "asshole", "bastard", "retard", "slut", "dickhead", "wtf", "stfu"];
const ALLOW: &[&str] = &["시발점", "시발역", "시발택시", "씹다", "씹어", "씹는", "씹고", "씹으", "되씹"];
const BAD: &[&str] = &[
    "씨발", "시발", "씨빨", "씨바", "ㅅㅂ", "ㅆㅂ", "씹", "좆", "존나", "지랄", "ㅈㄹ", "병신", "ㅂㅅ", "븅신", "빙신", "개새끼",
    "개새기", "개색기", "개색히", "ㄱㅅㄲ", "미친놈", "미친년", "엠창", "니미", "느금", "니애미", "느금마", "애미뒤", "썅", "쌍년",
    "쌍놈", "염병", "육시랄", "창녀", "걸레년", "한남충", "김치녀", "틀딱", "애자새", "좆같", "fuck", "motherfuck", "shit",
    "bitch", "nigger", "nigga", "faggot", "whore", "死ね", "殺すぞ", "ころすぞ", "くたばれ", "クソ野郎", "くそやろう", "クソが",
    "ちんこ", "まんこ", "キチガイ", "きちがい", "気違い", "ガイジ", "幹你娘", "幹你", "操你", "肏", "他媽的", "王八蛋", "婊子",
    "雞巴", "機掰", "靠北", "智障", "干你娘", "他妈的", "鸡巴", "傻逼", "傻屄", "草泥马", "操你妈", "贱人",
];

/// NFKC + lowercase + katakana→hiragana.
fn fold(s: &str) -> String {
    let n: String = s.nfkc().collect();
    n.to_lowercase()
        .chars()
        .map(|c| if ('\u{30a1}'..='\u{30f6}').contains(&c) { char::from_u32(c as u32 - 96).unwrap_or(c) } else { c })
        .collect()
}

fn strip(s: &str) -> String {
    s.chars()
        .filter(|c| !(c.is_whitespace() || c.is_ascii_digit() || "　·•.,_-~!?@#$%^&*()+=[]{}|\\/:;\"'<>`".contains(*c)))
        .collect()
}

/// True if the text contains a blocked word.
pub fn bad(text: &str) -> bool {
    let n = fold(text);
    if crate::js::trim(&n).is_empty() {
        return false;
    }
    let mut a = strip(&n);
    for w in ALLOW {
        a = a.replace(&strip(&fold(w)), "");
    }
    if BAD.iter().any(|w| a.contains(&strip(&fold(w)))) {
        return true;
    }
    n.split(|c: char| !c.is_ascii_lowercase()).filter(|w| !w.is_empty()).any(|w| WORD_EN.contains(&w))
}

/// Fields of an author object that fail the check.
pub fn author_bad(author: Option<&Value>) -> Vec<&'static str> {
    let Some(Value::Object(o)) = author else { return vec![] };
    ["name", "memo", "warnEtc", "link"]
        .into_iter()
        .filter(|k| bad(&crate::js::string_nullish(o.get(*k))))
        .collect()
}

pub const SITES: &[(&str, &str)] = &[
    ("x.com", "X"), ("twitter.com", "Twitter"), ("bsky.app", "Bluesky"), ("instagram.com", "Instagram"),
    ("threads.net", "Threads"), ("threads.com", ""), ("facebook.com", "Facebook"), ("youtube.com", "YouTube"),
    ("youtu.be", ""), ("twitch.tv", "Twitch"), ("tumblr.com", "Tumblr"), ("pixiv.net", "pixiv"), ("fanbox.cc", "FANBOX"),
    ("booth.pm", "BOOTH"), ("ko-fi.com", "Ko-fi"), ("patreon.com", "Patreon"), ("linktr.ee", "Linktree"),
    ("carrd.co", "Carrd"), ("straw.page", "Strawpage"), ("artstation.com", "ArtStation"), ("deviantart.com", "DeviantArt"),
    ("postype.com", "Postype"), ("tistory.com", "Tistory"), ("blog.naver.com", "Naver Blog"), ("chzzk.naver.com", "CHZZK"),
    ("crepe.cm", "crepe"), ("sooplive.co.kr", "SOOP"), ("afreecatv.com", ""), ("skeb.jp", "Skeb"), ("fantia.jp", "Fantia"),
    ("lit.link", "lit.link"), ("potofu.me", "POTOFU"), ("nicovideo.jp", "niconico"), ("misskey.io", "Misskey.io"),
    ("plurk.com", "Plurk"), ("gamer.com.tw", "巴哈姆特"), ("portaly.cc", "Portaly"), ("vocus.cc", "方格子"),
    ("bilibili.com", "bilibili"), ("weibo.com", "微博"), ("xiaohongshu.com", "小红书"), ("lofter.com", "LOFTER"),
    ("afdian.com", "爱发电"), ("afdian.net", ""), ("douyin.com", "抖音"),
];

/// Accept a fediverse handle or a link to a known profile site; else "".
pub fn link_ok(v: Option<&Value>) -> String {
    let raw: String = crate::js::string_nullish(v).chars().filter(|c| !crate::js::is_js_ws(*c)).collect();
    let o = crate::js::slice16(&raw, 100);
    if o.is_empty() {
        return String::new();
    }
    let handle = regex_lite_handle(&o);
    if handle {
        return if o.starts_with('@') { o } else { format!("@{o}") };
    }
    // ^(?:https?://)?([^/?#]+)([/?#][^\s"'<>`]*)?$
    let lower = o.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &o[8..]
    } else if lower.starts_with("http://") {
        &o[7..]
    } else {
        &o[..]
    };
    let split = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(split);
    if host.is_empty() || tail.chars().any(|c| c.is_whitespace() || "\"'<>`".contains(c)) {
        return String::new();
    }
    let mut h = host.to_lowercase();
    if let Some(s) = h.strip_prefix("www.") {
        h = s.to_string();
    } else if let Some(s) = h.strip_prefix("m.") {
        h = s.to_string();
    }
    if h.contains(['@', ':']) || !h.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-') {
        return String::new();
    }
    if SITES.iter().any(|(s, _)| h == *s || h.ends_with(&format!(".{s}"))) { o } else { String::new() }
}

/// `^@?[a-z0-9_][a-z0-9_.]{0,29}@[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,}$` (case-insensitive).
fn regex_lite_handle(s: &str) -> bool {
    let s = s.strip_prefix('@').unwrap_or(s);
    let Some((user, dom)) = s.split_once('@') else { return false };
    let u = user.as_bytes();
    if u.is_empty() || u.len() > 30 {
        return false;
    }
    let ok1 = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    if !ok1(u[0]) || !u[1..].iter().all(|&c| ok1(c) || c == b'.') {
        return false;
    }
    let parts: Vec<&str> = dom.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    let tld = parts[parts.len() - 1];
    tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && parts[..parts.len() - 1]
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn links() {
        assert_eq!(link_ok(Some(&json!("https://x.com/foo"))), "https://x.com/foo");
        assert_eq!(link_ok(Some(&json!("evil.com/x"))), "");
        assert_eq!(link_ok(Some(&json!("me@mastodon.social"))), "@me@mastodon.social");
        assert!(bad("You ass hole") == false);
        assert!(bad("f.u.c.k"));
    }
}
