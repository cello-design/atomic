//! Fast, deterministic, zero-allocation-per-comparison fuzzy ranking for Cmd K.
//!
//! Pre-normalizes indexed entries and queries into compact ASCII/Unicode buffers
//! with character-presence bitmasks and word spans so non-matching entries reject
//! in a few CPU cycles and matching entries rank cleanly by match quality and field.

const MAX_FIELD_CHARS: usize = 256;
const MAX_WORDS: usize = 32;
const MAX_QUERY_CHARS: usize = 96;
const MAX_QUERY_TOKENS: usize = 8;
const MAX_EDIT_LEN: usize = 32;

/// Pre-indexed searchable entry for one command, project, layer, token, or thread.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    name: Field,
    aliases: Field,
    hint: Field,
    detail: Field,
    all_mask: u64,
}

impl Entry {
    pub(super) fn new(name: &str, detail: &str, hint: &str, aliases: &str) -> Self {
        let name = Field::new(name);
        let aliases = Field::new(aliases);
        let hint = Field::new(hint);
        let detail = Field::new(detail);
        let all_mask = name.mask | aliases.mask | hint.mask | detail.mask;
        Self {
            name,
            aliases,
            hint,
            detail,
            all_mask,
        }
    }
}

/// Pre-normalized query parsed once per keystroke and scored against many entries.
#[derive(Clone, Debug)]
pub(super) struct Query {
    full: TextBuf,
    tokens_mask: u64,
    tokens: Vec<Token>,
}

impl Query {
    pub(super) fn new(raw: &str) -> Self {
        let (full, _, _, _) = normalize_field(raw, MAX_QUERY_CHARS);
        let mut tokens = Vec::new();
        let mut tokens_mask = 0u64;
        // Split normalized query on whitespace, and also split intra-token `_-/.`
        // when the chunk contains non-separator characters (preserving standalone
        // shortcut tokens such as `?`, `+`, `-`, `.`, `\`).
        let mut start = 0usize;
        let len = full.len();
        while start < len && tokens.len() < MAX_QUERY_TOKENS {
            while start < len && full.is_space_at(start) {
                start += 1;
            }
            if start >= len {
                break;
            }
            let mut end = start;
            let mut has_intra_sep = false;
            let mut has_non_sep = false;
            while end < len && !full.is_space_at(end) {
                let code = full.code_at(end);
                if is_intra_token_sep_code(code) {
                    has_intra_sep = true;
                } else {
                    has_non_sep = true;
                }
                end += 1;
            }
            if end > start {
                if has_intra_sep && has_non_sep {
                    let mut sub = start;
                    while sub < end && tokens.len() < MAX_QUERY_TOKENS {
                        while sub < end && is_intra_token_sep_code(full.code_at(sub)) {
                            sub += 1;
                        }
                        if sub >= end {
                            break;
                        }
                        let mut sub_end = sub;
                        while sub_end < end && !is_intra_token_sep_code(full.code_at(sub_end)) {
                            sub_end += 1;
                        }
                        if sub_end > sub {
                            let tok = Token::from_slice(&full, sub, sub_end.min(sub + MAX_QUERY_CHARS));
                            tokens_mask |= tok.mask;
                            tokens.push(tok);
                        }
                        sub = sub_end;
                    }
                } else {
                    let token_end = end.min(start + MAX_QUERY_CHARS);
                    let tok = Token::from_slice(&full, start, token_end);
                    tokens_mask |= tok.mask;
                    tokens.push(tok);
                }
            }
            start = end;
        }
        Self {
            full,
            tokens_mask,
            tokens,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// Returns `Some(score)` where higher is better, or `None` if the entry does not match.
    /// Performs zero heap allocations.
    pub(super) fn score(&self, entry: &Entry) -> Option<i32> {
        if self.tokens.is_empty() {
            return Some(0);
        }

        // Fast entry-level bitmask rejection across all tokens before any scanning.
        for token in &self.tokens {
            let max_edits = token.max_edits_overall();
            let missing = (token.mask & !entry.all_mask).count_ones();
            if missing > max_edits {
                return None;
            }
        }

        if self.tokens.len() == 1 {
            let m = score_token_across_fields(&self.tokens[0], entry)?;
            return Some(m.score);
        }

        let mut total: i32 = 0;
        let mut all_in_name = true;
        let mut prev_name_word: Option<u16> = None;
        let mut in_order_pairs: i32 = 0;
        let mut adjacent_pairs: i32 = 0;
        let mut reused_name_words: i32 = 0;

        for token in &self.tokens {
            let m = score_token_across_fields(token, entry)?;
            total += m.score;
            if m.field == FieldKind::Name {
                if let Some(prev) = prev_name_word {
                    if m.word_idx > prev {
                        in_order_pairs += 1;
                        if m.word_idx == prev + 1 {
                            adjacent_pairs += 1;
                        }
                    } else if m.word_idx == prev {
                        reused_name_words += 1;
                    }
                }
                prev_name_word = Some(m.word_idx);
            } else {
                all_in_name = false;
            }
        }

        if all_in_name {
            total += 450 + in_order_pairs * 260 + adjacent_pairs * 180 - reused_name_words * 160;
        }

        // Whole-query exact/prefix bonus (e.g. "design system", "new proj", "mod 1", "settings canvas").
        total += whole_query_bonus(&self.full, self.tokens_mask, entry);

        Some(total)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Name,
    Aliases,
    Hint,
    Detail,
}

#[derive(Clone, Copy, Debug)]
struct WordSpan {
    start: u16,
    end: u16,
    mask32: u32,
}

#[derive(Clone, Debug)]
enum TextBuf {
    Ascii(Vec<u8>),
    Unicode(Vec<char>),
}

impl TextBuf {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Ascii(v) => v.len(),
            Self::Unicode(v) => v.len(),
        }
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn is_space_at(&self, i: usize) -> bool {
        match self {
            Self::Ascii(v) => v[i] == b' ',
            Self::Unicode(v) => v[i] == ' ',
        }
    }

    #[inline]
    fn code_at(&self, i: usize) -> u32 {
        match self {
            Self::Ascii(v) => v[i] as u32,
            Self::Unicode(v) => v[i] as u32,
        }
    }
}

#[derive(Clone, Debug)]
struct Field {
    text: TextBuf,
    mask: u64,
    words: Vec<WordSpan>,
    is_path_like: bool,
}

impl Field {
    fn new(raw: &str) -> Self {
        let (text, mask, words, is_path_like) = normalize_field(raw, MAX_FIELD_CHARS);
        Self {
            text,
            mask,
            words,
            is_path_like,
        }
    }
}

#[derive(Clone, Debug)]
struct Token {
    text: TextBuf,
    mask: u64,
    mask32: u32,
}

impl Token {
    fn from_slice(src: &TextBuf, start: usize, end: usize) -> Self {
        let mut mask = 0u64;
        let mut mask32 = 0u32;
        let text = match src {
            TextBuf::Ascii(bytes) => {
                let slice = &bytes[start..end];
                for &b in slice {
                    let ch = b as char;
                    mask |= char_bit64(ch);
                    mask32 |= char_bit32(ch);
                }
                TextBuf::Ascii(slice.to_vec())
            }
            TextBuf::Unicode(chars) => {
                let slice = &chars[start..end];
                let mut all_ascii = true;
                for &ch in slice {
                    mask |= char_bit64(ch);
                    mask32 |= char_bit32(ch);
                    if !ch.is_ascii() {
                        all_ascii = false;
                    }
                }
                if all_ascii {
                    TextBuf::Ascii(slice.iter().map(|&c| c as u8).collect())
                } else {
                    TextBuf::Unicode(slice.to_vec())
                }
            }
        };
        Self { text, mask, mask32 }
    }

    #[inline]
    fn len(&self) -> usize {
        self.text.len()
    }

    #[inline]
    fn max_edits_overall(&self) -> u32 {
        match self.len() {
            0..=2 => 0,
            3..=5 => 1,
            _ => 2,
        }
    }

    #[inline]
    fn max_edits_for(&self, kind: FieldKind, is_path_like: bool) -> u32 {
        let base = self.max_edits_overall();
        match kind {
            FieldKind::Detail if is_path_like => 0,
            FieldKind::Detail => base.min(1),
            FieldKind::Hint => base.min(1),
            FieldKind::Name | FieldKind::Aliases => base,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TokenMatch {
    score: i32,
    field: FieldKind,
    word_idx: u16,
}

trait Sym: Copy + Eq {
    fn code(self) -> u32;
}

impl Sym for u8 {
    #[inline(always)]
    fn code(self) -> u32 {
        self as u32
    }
}

impl Sym for char {
    #[inline(always)]
    fn code(self) -> u32 {
        self as u32
    }
}

// ---------------------------------------------------------------------------
// Normalization & word segmentation
// ---------------------------------------------------------------------------

#[inline]
fn char_bit64(ch: char) -> u64 {
    let c = ch as u32;
    if (b'a' as u32..=b'z' as u32).contains(&c) {
        1u64 << (c - b'a' as u32)
    } else if (b'0' as u32..=b'9' as u32).contains(&c) {
        1u64 << (26 + (c - b'0' as u32))
    } else {
        let bucket = (c.wrapping_mul(2654435761) >> 27) % 26;
        1u64 << (36 + bucket)
    }
}

#[inline]
fn char_bit32(ch: char) -> u32 {
    let c = ch as u32;
    if (b'a' as u32..=b'z' as u32).contains(&c) {
        1u32 << (c - b'a' as u32)
    } else {
        let bucket = (c.wrapping_mul(2654435761) >> 27) % 6;
        1u32 << (26 + bucket)
    }
}

#[inline]
fn char_bit64_ascii(b: u8) -> u64 {
    if b.is_ascii_lowercase() {
        1u64 << (b - b'a')
    } else if b.is_ascii_digit() {
        1u64 << (26 + (b - b'0'))
    } else {
        let bucket = ((b as u32).wrapping_mul(2654435761) >> 27) % 26;
        1u64 << (36 + bucket)
    }
}

#[inline]
fn char_bit32_ascii(b: u8) -> u32 {
    if b.is_ascii_lowercase() {
        1u32 << (b - b'a')
    } else {
        let bucket = ((b as u32).wrapping_mul(2654435761) >> 27) % 6;
        1u32 << (26 + bucket)
    }
}

#[inline]
fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x0640
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06ED
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

#[inline]
fn is_intra_token_sep_code(c: u32) -> bool {
    matches!(c, 0x5F | 0x2D | 0x2F | 0x2E) // '_', '-', '/', '.'
}

#[inline]
fn is_canon_sep_code(c: u32) -> bool {
    matches!(
        c,
        0x20 // ' '
            | 0x5F // '_'
            | 0x2D // '-'
            | 0x2F // '/'
            | 0x2E // '.'
            | 0x7C // '|'
            | 0x00B7 // '·'
            | 0x2022 // '•'
            | 0x30FB // '・'
    )
}

#[inline]
fn is_unspaced_script_code(c: u32) -> bool {
    matches!(
        c,
        0x3040..=0x309F // Hiragana
            | 0x30A0..=0x30FF // Katakana
            | 0x31F0..=0x31FF // Katakana Phonetic Extensions
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0x0E00..=0x0E7F // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x20000..=0x2FA1F // CJK Extensions B-F & Compat
    )
}

#[inline]
fn is_word_separator_ascii(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'/' | b'\\'
                | b'-'
                | b'_'
                | b'.'
                | b':'
                | b';'
                | b','
                | b'|'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
        )
}

#[inline]
fn is_word_separator(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '/' | '\\'
                | '-'
                | '_'
                | '.'
                | ':'
                | ';'
                | ','
                | '|'
                | '·'
                | '•'
                | '・'
                | '、'
                | '。'
                | '「'
                | '」'
                | '『'
                | '』'
                | '【'
                | '】'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
        )
}

#[inline]
fn is_visual_divider(ch: char) -> bool {
    matches!(ch, '·' | '•' | '|' | '・')
}

/// Folds Latin/Vietnamese/Greek/Cyrillic/Arabic diacritics, full-width ASCII,
/// Katakana->Hiragana, and common Unicode punctuation while preserving non-Latin scripts.
fn fold_char(ch: char, mut emit: impl FnMut(char)) {
    if ch.is_ascii() {
        emit(ch.to_ascii_lowercase());
        return;
    }
    if is_combining_mark(ch) {
        return;
    }
    match ch {
        '\u{FF01}'..='\u{FF5E}' => {
            let ascii = ((ch as u32 - 0xFEE0) as u8) as char;
            emit(ascii.to_ascii_lowercase());
            return;
        }
        '\u{30A1}'..='\u{30F6}' => {
            if let Some(hira) = char::from_u32(ch as u32 - 0x60) {
                emit(hira);
                return;
            }
        }
        '\u{2212}' | '\u{2010}'..='\u{2015}' => {
            emit('-');
            return;
        }
        '\u{2018}' | '\u{2019}' => {
            emit('\'');
            return;
        }
        '\u{201C}' | '\u{201D}' => {
            emit('"');
            return;
        }
        _ => {}
    }
    for lc in ch.to_lowercase() {
        if is_combining_mark(lc) {
            continue;
        }
        let folded = match lc {
            // Latin & Vietnamese diacritics
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ǻ' | 'ạ' | 'ả' | 'ấ'
            | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => "a",
            'æ' | 'ǽ' => "ae",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề'
            | 'ể' | 'ễ' | 'ệ' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ĥ' | 'ħ' => "h",
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' | 'ỉ' | 'ị' => "i",
            'ĵ' => "j",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ǒ' | 'ǿ' | 'ọ' | 'ỏ'
            | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => "o",
            'œ' => "oe",
            'ŕ' | 'ŗ' | 'ř' => "r",
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
            'ß' => "ss",
            'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
            'þ' => "th",
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ǔ' | 'ụ' | 'ủ'
            | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => "u",
            'ŵ' => "w",
            'ý' | 'ÿ' | 'ŷ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            // Greek tonos, dialytika, polytonic vowels, and final sigma
            'ά' | 'ἀ' | 'ἁ' | 'ἂ' | 'ἃ' | 'ἄ' | 'ἅ' | 'ἆ' | 'ἇ' | 'ὰ' | 'ᾶ' => "α",
            'έ' | 'ἐ' | 'ἑ' | 'ἒ' | 'ἓ' | 'ἔ' | 'ἕ' | 'ὲ' => "ε",
            'ή' | 'ἠ' | 'ἡ' | 'ἢ' | 'ἣ' | 'ἤ' | 'ἥ' | 'ἦ' | 'ἧ' | 'ὴ' | 'ῆ' => "η",
            'ί' | 'ϊ' | 'ΐ' | 'ἰ' | 'ἱ' | 'ἲ' | 'ἳ' | 'ἴ' | 'ἵ' | 'ἶ' | 'ἷ' | 'ὶ' | 'ῖ' => "ι",
            'ό' | 'ὀ' | 'ὁ' | 'ὂ' | 'ὃ' | 'ὄ' | 'ὅ' | 'ὸ' => "ο",
            'ύ' | 'ϋ' | 'ΰ' | 'ὐ' | 'ὑ' | 'ὒ' | 'ὓ' | 'ὔ' | 'ὕ' | 'ὖ' | 'ὗ' | 'ὺ' | 'ῦ' => "υ",
            'ώ' | 'ὠ' | 'ὡ' | 'ὢ' | 'ὣ' | 'ὤ' | 'ὥ' | 'ὦ' | 'ὧ' | 'ὼ' | 'ῶ' => "ω",
            'ς' => "σ",
            // Cyrillic
            'ё' => "е",
            // Arabic alef variants, ta-marbuta, alef-maksura
            'أ' | 'إ' | 'آ' | 'ٱ' => "ا",
            'ة' => "ه",
            'ى' => "ي",
            _ => {
                emit(lc);
                continue;
            }
        };
        for fc in folded.chars() {
            emit(fc);
        }
    }
}

fn normalize_field_ascii(raw: &[u8], max_chars: usize) -> (TextBuf, u64, Vec<WordSpan>, bool) {
    let limit = max_chars.min(MAX_FIELD_CHARS);
    let mut bytes = Vec::with_capacity(raw.len().min(limit));
    let mut camel_breaks = [false; MAX_FIELD_CHARS];
    let mut mask = 0u64;
    let mut path_seps = 0u32;

    let mut prev_lower = false;
    let mut prev_upper = false;
    let mut prev_space = true;

    for (i, &b) in raw.iter().enumerate() {
        if bytes.len() >= limit {
            break;
        }
        if b == b'/' || b == b'\\' {
            path_seps += 1;
        }
        if b.is_ascii_whitespace() {
            if !prev_space {
                bytes.push(b' ');
                prev_space = true;
            }
            prev_lower = false;
            prev_upper = false;
            continue;
        }

        let is_upper = b.is_ascii_uppercase();
        let is_lower = b.is_ascii_lowercase();
        let next_lower = raw.get(i + 1).is_some_and(u8::is_ascii_lowercase);
        let camel_break = (prev_lower && is_upper) || (prev_upper && is_upper && next_lower);

        let lc = b.to_ascii_lowercase();
        let idx = bytes.len();
        mask |= char_bit64_ascii(lc);
        bytes.push(lc);
        camel_breaks[idx] = camel_break;

        prev_lower = is_lower;
        prev_upper = is_upper;
        prev_space = false;
    }

    while bytes.last() == Some(&b' ') {
        bytes.pop();
    }

    let words = extract_words_ascii(&bytes, &camel_breaks[..bytes.len()]);
    (TextBuf::Ascii(bytes), mask, words, path_seps >= 2)
}

fn extract_words_ascii(bytes: &[u8], camel_breaks: &[bool]) -> Vec<WordSpan> {
    let mut words = Vec::new();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len && words.len() < MAX_WORDS {
        if bytes[i] == b' ' || bytes[i] == b'|' {
            i += 1;
            continue;
        }

        if is_word_separator_ascii(bytes[i]) {
            let prev_ws = i == 0 || bytes[i - 1] == b' ';
            let start = i;
            let mut m = 0u32;
            while i < len && is_word_separator_ascii(bytes[i]) && bytes[i] != b' ' && bytes[i] != b'|' {
                m |= char_bit32_ascii(bytes[i]);
                i += 1;
            }
            let next_ws = i == len || bytes[i] == b' ';
            if prev_ws && next_ws && i > start {
                words.push(WordSpan {
                    start: start as u16,
                    end: i as u16,
                    mask32: m,
                });
            }
            continue;
        }

        let start = i;
        let mut m = char_bit32_ascii(bytes[i]);
        i += 1;
        while i < len && !is_word_separator_ascii(bytes[i]) && !camel_breaks[i] {
            m |= char_bit32_ascii(bytes[i]);
            i += 1;
        }
        words.push(WordSpan {
            start: start as u16,
            end: i as u16,
            mask32: m,
        });
    }

    words
}

fn normalize_field(raw: &str, max_chars: usize) -> (TextBuf, u64, Vec<WordSpan>, bool) {
    if raw.is_ascii() {
        return normalize_field_ascii(raw.as_bytes(), max_chars);
    }
    let mut chars: Vec<char> = Vec::with_capacity(raw.len().min(max_chars));
    let mut camel_breaks: Vec<bool> = Vec::with_capacity(raw.len().min(max_chars));
    let mut all_ascii = true;
    let mut mask = 0u64;
    let mut path_seps = 0u32;

    let mut iter = raw.chars().peekable();
    let mut prev_lower = false;
    let mut prev_upper = false;
    let mut prev_space = true;

    while let Some(ch) = iter.next() {
        if chars.len() >= max_chars {
            break;
        }
        if ch == '/' || ch == '\\' {
            path_seps += 1;
        }
        if ch.is_whitespace() {
            if !prev_space && chars.len() < max_chars {
                chars.push(' ');
                camel_breaks.push(false);
                prev_space = true;
            }
            prev_lower = false;
            prev_upper = false;
            continue;
        }
        if is_combining_mark(ch) {
            continue;
        }

        let is_upper = ch.is_uppercase();
        let is_lower = ch.is_lowercase();
        let next_lower = iter.peek().is_some_and(|n| n.is_lowercase());
        let camel_break = (prev_lower && is_upper) || (prev_upper && is_upper && next_lower);

        let mut first_emitted = true;
        fold_char(ch, |fc| {
            if chars.len() >= max_chars {
                return;
            }
            if fc.is_whitespace() {
                if !prev_space {
                    chars.push(' ');
                    camel_breaks.push(false);
                    prev_space = true;
                }
                return;
            }
            if !fc.is_ascii() {
                all_ascii = false;
            }
            mask |= char_bit64(fc);
            chars.push(fc);
            camel_breaks.push(first_emitted && camel_break);
            first_emitted = false;
            prev_space = false;
        });

        prev_lower = is_lower;
        prev_upper = is_upper;
    }

    while chars.last() == Some(&' ') {
        chars.pop();
        camel_breaks.pop();
    }

    let words = extract_words(&chars, &camel_breaks);
    let text = if all_ascii {
        TextBuf::Ascii(chars.into_iter().map(|c| c as u8).collect())
    } else {
        TextBuf::Unicode(chars)
    };

    (text, mask, words, path_seps >= 2)
}

fn extract_words(chars: &[char], camel_breaks: &[bool]) -> Vec<WordSpan> {
    let mut words = Vec::new();
    let len = chars.len();
    let mut i = 0usize;

    while i < len && words.len() < MAX_WORDS {
        // Skip spaces and visual dividers.
        if chars[i] == ' ' || is_visual_divider(chars[i]) {
            i += 1;
            continue;
        }

        if is_word_separator(chars[i]) {
            // Standalone non-divider punctuation (e.g. `,`, `.`, `\`, `-` in shortcuts)
            // becomes a word if it sits between whitespace boundaries.
            let prev_ws = i == 0 || chars[i - 1] == ' ';
            let start = i;
            let mut m = 0u32;
            while i < len && is_word_separator(chars[i]) && chars[i] != ' ' && !is_visual_divider(chars[i]) {
                m |= char_bit32(chars[i]);
                i += 1;
            }
            let next_ws = i == len || chars[i] == ' ';
            if prev_ws && next_ws && i > start {
                words.push(WordSpan {
                    start: start as u16,
                    end: i as u16,
                    mask32: m,
                });
            }
            continue;
        }

        let start = i;
        let mut m = char_bit32(chars[i]);
        i += 1;
        while i < len && !is_word_separator(chars[i]) && !camel_breaks[i] {
            m |= char_bit32(chars[i]);
            i += 1;
        }
        words.push(WordSpan {
            start: start as u16,
            end: i as u16,
            mask32: m,
        });
    }

    words
}

// ---------------------------------------------------------------------------
// Scoring dispatch
// ---------------------------------------------------------------------------

fn score_token_across_fields(token: &Token, entry: &Entry) -> Option<TokenMatch> {
    let mut best: Option<TokenMatch> = None;

    for (kind, field) in [
        (FieldKind::Name, &entry.name),
        (FieldKind::Aliases, &entry.aliases),
        (FieldKind::Hint, &entry.hint),
        (FieldKind::Detail, &entry.detail),
    ] {
        if field.text.is_empty() {
            continue;
        }
        if let Some((raw_score, word_idx)) = score_token_in_field_dispatch(field, token, kind) {
            let weighted = apply_field_weight(raw_score, kind, field.is_path_like);
            if best.is_none_or(|b| weighted > b.score) {
                best = Some(TokenMatch {
                    score: weighted,
                    field: kind,
                    word_idx,
                });
            }
        }
    }

    best
}

#[inline]
fn apply_field_weight(raw: i32, kind: FieldKind, is_path_like: bool) -> i32 {
    match kind {
        FieldKind::Name => raw,
        FieldKind::Aliases => (raw * 88) / 100,
        FieldKind::Hint => (raw * 82) / 100,
        FieldKind::Detail if is_path_like => (raw * 50) / 100,
        FieldKind::Detail => (raw * 65) / 100,
    }
}

fn whole_query_bonus(full: &TextBuf, tokens_mask: u64, entry: &Entry) -> i32 {
    let mut best = 0i32;
    for (field, exact_bonus, prefix_bonus) in [
        (&entry.name, 2_200, 1_100),
        (&entry.aliases, 1_600, 800),
        (&entry.hint, 1_500, 700),
    ] {
        if field.text.is_empty() || (field.mask & tokens_mask) != tokens_mask {
            continue;
        }
        let bonus = match (&field.text, full) {
            (TextBuf::Ascii(f), TextBuf::Ascii(q)) => {
                whole_slice_bonus(f, q, exact_bonus, prefix_bonus)
            }
            (TextBuf::Ascii(f), TextBuf::Unicode(q)) => {
                whole_slice_bonus(f, q, exact_bonus, prefix_bonus)
            }
            (TextBuf::Unicode(f), TextBuf::Ascii(q)) => {
                whole_slice_bonus(f, q, exact_bonus, prefix_bonus)
            }
            (TextBuf::Unicode(f), TextBuf::Unicode(q)) => {
                whole_slice_bonus(f, q, exact_bonus, prefix_bonus)
            }
        };
        if bonus > best {
            best = bonus;
        }
    }
    best
}

#[inline]
fn whole_slice_bonus<F: Sym, Q: Sym>(f: &[F], q: &[Q], exact: i32, prefix: i32) -> i32 {
    if f.len() == q.len() && slices_eq(f, q) {
        return exact;
    }
    if starts_with(f, q) {
        return prefix - len_penalty(f.len() - q.len());
    }
    // Canonical divider/separator-stripped comparison so e.g.
    // "settings canvas" matches "Settings · Canvas" and "on-accent" matches "on_accent".
    let mut fi = 0usize;
    let mut qi = 0usize;
    while fi < f.len() && is_canon_sep_code(f[fi].code()) {
        fi += 1;
    }
    while qi < q.len() && is_canon_sep_code(q[qi].code()) {
        qi += 1;
    }
    if qi >= q.len() {
        return 0;
    }
    while qi < q.len() {
        if is_canon_sep_code(q[qi].code()) {
            while qi < q.len() && is_canon_sep_code(q[qi].code()) {
                qi += 1;
            }
            if qi >= q.len() {
                break;
            }
            let sep_start = fi;
            while fi < f.len() && is_canon_sep_code(f[fi].code()) {
                fi += 1;
            }
            if fi == sep_start {
                return 0;
            }
        } else {
            if fi >= f.len() || f[fi].code() != q[qi].code() {
                return 0;
            }
            fi += 1;
            qi += 1;
        }
    }
    while fi < f.len() && is_canon_sep_code(f[fi].code()) {
        fi += 1;
    }
    if fi == f.len() {
        exact - 50
    } else {
        prefix - len_penalty(f.len() - fi)
    }
}

#[inline]
fn score_token_in_field_dispatch(
    field: &Field,
    token: &Token,
    kind: FieldKind,
) -> Option<(i32, u16)> {
    match (&field.text, &token.text) {
        (TextBuf::Ascii(f), TextBuf::Ascii(q)) => score_token_in_field(field, f, token, q, kind),
        (TextBuf::Ascii(f), TextBuf::Unicode(q)) => score_token_in_field(field, f, token, q, kind),
        (TextBuf::Unicode(f), TextBuf::Ascii(q)) => score_token_in_field(field, f, token, q, kind),
        (TextBuf::Unicode(f), TextBuf::Unicode(q)) => {
            score_token_in_field(field, f, token, q, kind)
        }
    }
}

// ---------------------------------------------------------------------------
// Generic zero-allocation token-in-field matcher
// ---------------------------------------------------------------------------

#[inline]
fn pos_penalty(word_idx: usize) -> i32 {
    (word_idx.min(12) as i32) * 85
}

#[inline]
fn len_penalty(excess: usize) -> i32 {
    (excess.min(48) as i32) * 8
}

#[inline]
fn slices_eq<A: Sym, B: Sym>(a: &[A], b: &[B]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for i in 0..a.len() {
        if a[i].code() != b[i].code() {
            return false;
        }
    }
    true
}

#[inline]
fn starts_with<A: Sym, B: Sym>(hay: &[A], needle: &[B]) -> bool {
    if needle.len() > hay.len() {
        return false;
    }
    for i in 0..needle.len() {
        if hay[i].code() != needle[i].code() {
            return false;
        }
    }
    true
}

#[inline]
fn find_subslice<A: Sym, B: Sym>(hay: &[A], needle: &[B]) -> Option<usize> {
    let nlen = needle.len();
    if nlen == 0 || nlen > hay.len() {
        return None;
    }
    let first = needle[0].code();
    let limit = hay.len() - nlen;
    let mut i = 0;
    while i <= limit {
        if hay[i].code() == first {
            let mut ok = true;
            let mut j = 1;
            while j < nlen {
                if hay[i + j].code() != needle[j].code() {
                    ok = false;
                    break;
                }
                j += 1;
            }
            if ok {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn score_token_in_field<F: Sym, Q: Sym>(
    field: &Field,
    f: &[F],
    token: &Token,
    q: &[Q],
    kind: FieldKind,
) -> Option<(i32, u16)> {
    let qlen = q.len();
    if qlen == 0 || f.is_empty() {
        return None;
    }

    let max_edits = token.max_edits_for(kind, field.is_path_like);
    let field_missing = (token.mask & !field.mask).count_ones();
    if field_missing > max_edits {
        return None;
    }

    // 1. Full-field exact & prefix matches (fast path).
    if field_missing == 0 && qlen <= f.len() {
        if f.len() == qlen && slices_eq(f, q) {
            return Some((10_000, 0));
        }
        if starts_with(f, q) {
            let boundary_after = field
                .words
                .first()
                .is_some_and(|w| w.start == 0 && w.end as usize == qlen);
            let base = if boundary_after { 9_200 } else { 8_700 };
            return Some((base - len_penalty(f.len() - qlen), 0));
        }
    }

    let mut best: Option<(i32, u16)> = None;
    let update = |best: &mut Option<(i32, u16)>, score: i32, wi: usize| {
        if best.is_none_or(|(b, _)| score > b) {
            *best = Some((score, wi as u16));
        }
    };

    // 2. Per-word exact, prefix, substring, compact subsequence, and typo matching.
    for (wi, w) in field.words.iter().enumerate() {
        let word_missing = (token.mask32 & !w.mask32).count_ones();
        if word_missing > max_edits {
            continue;
        }
        let ws = &f[w.start as usize..w.end as usize];
        let wlen = ws.len();

        if word_missing == 0 && qlen <= wlen {
            if wlen == qlen && slices_eq(ws, q) {
                let s = 8_600 - pos_penalty(wi) - len_penalty(f.len() - qlen);
                update(&mut best, s, wi);
                continue;
            }
            if starts_with(ws, q) {
                let s = 8_100
                    - pos_penalty(wi)
                    - ((wlen - qlen).min(20) as i32) * 12
                    - len_penalty(f.len() - qlen);
                update(&mut best, s, wi);
                continue;
            }
            if qlen >= 2 || (qlen == 1 && is_unspaced_script_code(q[0].code())) {
                if let Some(pos) = find_subslice(ws, q) {
                    let s = 6_800
                        - pos_penalty(wi)
                        - (pos.min(16) as i32) * 35
                        - ((wlen - qlen).min(20) as i32) * 10
                        - len_penalty(f.len() - qlen) / 2;
                    update(&mut best, s, wi);
                    continue;
                }
                if best.is_none_or(|(b, _)| b < 6_300)
                    && let Some(sub_score) =
                        match_word_subsequence(ws, q, kind, field.is_path_like)
                {
                    let s = sub_score - pos_penalty(wi) - len_penalty(f.len() - qlen) / 2;
                    update(&mut best, s, wi);
                    continue;
                }
            }
        }

        // Edit-distance / typo matching (only when no strong direct match yet).
        if max_edits > 0 && qlen <= MAX_EDIT_LEN && best.is_none_or(|(b, _)| b < 5_200) {
            if let Some(typo_score) = match_word_typo(ws, q, max_edits as u8) {
                let s = typo_score - pos_penalty(wi) - len_penalty(f.len().saturating_sub(qlen));
                update(&mut best, s, wi);
            }
        }
    }

    // 3. Cross-word initials / acronym match & multi-word substring (e.g. "ds", "epng", "zts").
    if field_missing == 0
        && qlen >= 2
        && field.words.len() >= 2
        && !(kind == FieldKind::Detail && field.is_path_like)
        && best.is_none_or(|(b, _)| b < 7_600)
    {
        if let Some((acro_score, start_wi)) = match_acronym(f, &field.words, q) {
            let s = acro_score - len_penalty(f.len().saturating_sub(qlen)) / 2;
            update(&mut best, s, start_wi);
        } else if qlen <= f.len()
            && best.is_none_or(|(b, _)| b < 6_600)
            && let Some(pos) = find_subslice(f, q)
        {
            let s = 6_500 - (pos.min(24) as i32) * 20 - len_penalty(f.len() - qlen) / 2;
            update(&mut best, s, 0);
        }
    }

    best
}

/// Compact subsequence match strictly within a single word.
fn match_word_subsequence<F: Sym, Q: Sym>(
    ws: &[F],
    q: &[Q],
    kind: FieldKind,
    is_path_like: bool,
) -> Option<i32> {
    let qlen = q.len();
    let wlen = ws.len();
    if qlen < 2 || qlen >= wlen {
        return None;
    }

    let first_code = q[0].code();
    let start = if ws[0].code() == first_code {
        0
    } else {
        if qlen == 2 || (kind == FieldKind::Detail && is_path_like) {
            return None;
        }
        let mut found = None;
        for (i, &c) in ws.iter().enumerate().take(wlen - qlen + 1) {
            if c.code() == first_code {
                found = Some(i);
                break;
            }
        }
        found?
    };

    if kind == FieldKind::Detail && is_path_like && wlen > qlen + 3 {
        return None;
    }

    let mut qi = 1usize;
    let mut prev_pos = start;
    let mut contiguous = 0i32;
    let mut total_gaps = 0usize;

    for (pos, &c) in ws.iter().enumerate().skip(start + 1) {
        if qi == qlen {
            break;
        }
        if c.code() == q[qi].code() {
            if pos == prev_pos + 1 {
                contiguous += 1;
            } else {
                total_gaps += pos - prev_pos - 1;
            }
            prev_pos = pos;
            qi += 1;
        }
    }

    if qi < qlen {
        return None;
    }

    let span = prev_pos - start + 1;
    // Compactness guards to avoid accidental loose matches.
    if qlen == 2 && span > 4 {
        return None;
    }
    if span > qlen * 2 + 2 {
        return None;
    }
    if start > 0 && contiguous == 0 && wlen > qlen + 3 {
        return None;
    }

    let start_bonus = if start == 0 {
        350
    } else {
        -(start.min(8) as i32) * 70
    };
    let tail_penalty = ((wlen - 1 - prev_pos).min(12) as i32) * 15;
    let score = 5_600 + start_bonus + contiguous * 65 - (total_gaps.min(16) as i32) * 55 - tail_penalty;
    Some(score)
}

/// Acronym / word-initials matcher across multiple words in a field.
/// Every query character must either continue the current word contiguously or jump
/// to the start of a subsequent word (skipping at most 1 intermediate word).
/// Uses bounded backtracking so ambiguous prefixes like "syss" -> "System · Settings"
/// or "savv" -> "Save version" succeed without exponential blowup.
fn match_acronym<F: Sym, Q: Sym>(f: &[F], words: &[WordSpan], q: &[Q]) -> Option<(i32, usize)> {
    let qlen = q.len();
    let wcount = words.len();
    if qlen < 2 || wcount < 2 || qlen > MAX_EDIT_LEN {
        return None;
    }

    #[allow(clippy::too_many_arguments)]
    fn dfs<F: Sym, Q: Sym>(
        f: &[F],
        words: &[WordSpan],
        q: &[Q],
        qi: usize,
        cur_wi: usize,
        cur_off: usize,
        words_used: usize,
        skipped_words: usize,
        pure_initials: bool,
        start_wi: usize,
        budget: &mut u16,
        best_for_start: &mut Option<i32>,
    ) {
        if *budget == 0 {
            return;
        }
        *budget -= 1;

        if qi == q.len() {
            if words_used >= 2 {
                let base = if pure_initials && skipped_words == 0 {
                    7_400
                } else {
                    7_150 - (skipped_words as i32) * 240
                };
                let score = base - pos_penalty(start_wi);
                if best_for_start.is_none_or(|b| score > b) {
                    *best_for_start = Some(score);
                }
            }
            return;
        }

        let optimal = 7_400 - pos_penalty(start_wi);
        if best_for_start.is_some_and(|b| b >= optimal) {
            return;
        }

        let target = q[qi].code();
        let wcount = words.len();

        // 1. Try jumping to the immediate next word's initial.
        if cur_wi + 1 < wcount && f[words[cur_wi + 1].start as usize].code() == target {
            dfs(
                f,
                words,
                q,
                qi + 1,
                cur_wi + 1,
                1,
                words_used + 1,
                skipped_words,
                pure_initials,
                start_wi,
                budget,
                best_for_start,
            );
        }

        // 2. Try continuing the current word contiguously.
        let cw = words[cur_wi];
        let cw_len = (cw.end - cw.start) as usize;
        if cur_off < cw_len && f[cw.start as usize + cur_off].code() == target {
            dfs(
                f,
                words,
                q,
                qi + 1,
                cur_wi,
                cur_off + 1,
                words_used,
                skipped_words,
                false,
                start_wi,
                budget,
                best_for_start,
            );
        }

        // 3. Try skipping 1 intermediate word (e.g. "Zoom to selection" -> "zs").
        if cur_wi + 2 < wcount && f[words[cur_wi + 2].start as usize].code() == target {
            dfs(
                f,
                words,
                q,
                qi + 1,
                cur_wi + 2,
                1,
                words_used + 1,
                skipped_words + 1,
                pure_initials,
                start_wi,
                budget,
                best_for_start,
            );
        }
    }

    let first_code = q[0].code();
    let mut best: Option<(i32, usize)> = None;

    for start_wi in 0..wcount {
        let w0 = words[start_wi];
        if f[w0.start as usize].code() != first_code {
            continue;
        }

        let mut budget = 64u16;
        let mut best_for_start = None;
        dfs(
            f,
            words,
            q,
            1,
            start_wi,
            1,
            1,
            0,
            true,
            start_wi,
            &mut budget,
            &mut best_for_start,
        );

        if let Some(score) = best_for_start
            && best.is_none_or(|(b, _)| score > b)
        {
            best = Some((score, start_wi));
        }
    }

    best
}

/// Optimal String Alignment (restricted Damerau-Levenshtein) typo matching against a word
/// (full-word and prefix-word in one stack-allocated pass).
fn match_word_typo<F: Sym, Q: Sym>(ws: &[F], q: &[Q], max_edits: u8) -> Option<i32> {
    let qlen = q.len();
    let wlen = ws.len();
    if qlen < 3 || wlen < 3 || qlen > MAX_EDIT_LEN {
        return None;
    }

    let max_d = max_edits as usize;
    if wlen + max_d < qlen {
        return None;
    }

    // Anchor first character (or transposition of first two characters) for 2-edit tolerance
    // and for prefix-typo checks so unrelated words cannot match weakly.
    let first_anchored = ws[0].code() == q[0].code()
        || (ws[0].code() == q[1].code() && ws[1].code() == q[0].code());

    let effective_max = if max_edits >= 2 && (!first_anchored || wlen < 5) {
        1u8
    } else {
        max_edits
    };

    let check_prefix = wlen > qlen + effective_max as usize;
    if check_prefix && (qlen < 4 || !first_anchored) {
        return None;
    }

    let slice_len = wlen.min(qlen + effective_max as usize).min(MAX_EDIT_LEN);
    let target = &ws[..slice_len];
    let is_full_word = slice_len == wlen;

    let (full_dist, prefix_dist) = osa_full_and_prefix(q, target, effective_max)?;

    if is_full_word && let Some(d) = full_dist {
        let base = if d == 1 {
            let transposed = qlen == wlen && is_adjacent_transposition(q, target);
            4_900 + if transposed { 200 } else { 0 }
        } else {
            3_900
        };
        return Some(base);
    }

    if let Some(d) = prefix_dist {
        let base = if d == 1 { 4_450 } else { 3_450 };
        let tail = ((wlen.saturating_sub(qlen)).min(16) as i32) * 15;
        return Some(base - tail);
    }

    None
}

#[inline]
fn is_adjacent_transposition<A: Sym, B: Sym>(a: &[A], b: &[B]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() && a[i].code() == b[i].code() {
        i += 1;
    }
    if i + 1 >= a.len() {
        return false;
    }
    if a[i].code() != b[i + 1].code() || a[i + 1].code() != b[i].code() {
        return false;
    }
    for j in (i + 2)..a.len() {
        if a[j].code() != b[j].code() {
            return false;
        }
    }
    true
}

/// Computes `(full_distance, prefix_distance)` using stack-allocated OSA DP.
/// Returns `None` early as soon as no cell in the current row is `<= max_dist`.
fn osa_full_and_prefix<A: Sym, B: Sym>(
    a: &[A],
    b: &[B],
    max_dist: u8,
) -> Option<(Option<u8>, Option<u8>)> {
    let m = a.len();
    let n = b.len();
    debug_assert!(m <= MAX_EDIT_LEN && n <= MAX_EDIT_LEN);

    let mut prev2 = [0u8; MAX_EDIT_LEN + 1];
    let mut prev1 = [0u8; MAX_EDIT_LEN + 1];
    let mut curr = [0u8; MAX_EDIT_LEN + 1];

    for j in 0..=n {
        prev1[j] = j as u8;
    }

    for i in 1..=m {
        curr[0] = i as u8;
        let mut row_min = curr[0];
        let ac = a[i - 1].code();
        let ac_prev = if i > 1 { a[i - 2].code() } else { 0 };

        for j in 1..=n {
            let bc = b[j - 1].code();
            let cost = u8::from(ac != bc);
            let mut d = (prev1[j] + 1).min(curr[j - 1] + 1).min(prev1[j - 1] + cost);

            if i > 1 && j > 1 && ac == b[j - 2].code() && ac_prev == bc {
                d = d.min(prev2[j - 2] + 1);
            }

            curr[j] = d;
            if d < row_min {
                row_min = d;
            }
        }

        if row_min > max_dist {
            return None;
        }

        prev2[..=n].copy_from_slice(&prev1[..=n]);
        prev1[..=n].copy_from_slice(&curr[..=n]);
    }

    let full = (prev1[n] <= max_dist).then_some(prev1[n]);
    let min_j = m.saturating_sub(max_dist as usize).min(n);
    let mut best_prefix = u8::MAX;
    for &v in &prev1[min_j..=n] {
        if v < best_prefix {
            best_prefix = v;
        }
    }
    let prefix = (best_prefix <= max_dist).then_some(best_prefix);

    if full.is_none() && prefix.is_none() {
        None
    } else {
        Some((full, prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank_names<'a>(query: &str, items: &[(&'a str, &str, &str, &str)]) -> Vec<&'a str> {
        let q = Query::new(query);
        let mut scored: Vec<(i32, usize, &'a str)> = items
            .iter()
            .enumerate()
            .filter_map(|(i, &(n, d, h, a))| {
                let e = Entry::new(n, d, h, a);
                q.score(&e).map(|s| (s, i, n))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, _, n)| n).collect()
    }

    fn catalog() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
        vec![
            ("Symbol", "Frame · Identity", "", ""),
            ("Nucleus", "Frame · Identity", "", ""),
            ("App icon", "Frame · Identity", "", ""),
            ("Compact", "Frame · Nucleus · Identity", "", ""),
            ("Design system", "", "Ctrl 2", "tokens"),
            ("Settings", "", "Ctrl ,", "preferences"),
            ("Settings · Canvas", "Canvas grid, snap, and rulers", "", ""),
            ("Keyboard shortcuts", "", "?", "hotkeys"),
            ("Export PNG", "", "png", ""),
            ("Prepare Slate MOV", "", "", ""),
            ("Edit gradient", "", "", ""),
            ("accent", "#e85d04 · Identity", "", ""),
            ("ink", "#111418 · Identity", "", ""),
            ("Zoom to selection", "", "Shift 2", ""),
            ("Moodboard", "", "Ctrl 3", ""),
            ("Fit canvas", "", "Shift 1", ""),
            ("New project", "", "Ctrl N", ""),
            ("Versions", "", "Ctrl 5", ""),
            ("Zoom in", "", "+", ""),
            ("Zoom out", "", "−", ""),
            (
                "Old project",
                "Recent · /Users/alex/Documents/projects/design-system/nucleus/identity",
                "",
                "",
            ),
        ]
    }

    #[test]
    fn empty_query_behaves_deterministically() {
        let q = Query::new("   ");
        assert!(q.is_empty());
        let e = Entry::new("Settings", "", "Ctrl ,", "");
        assert_eq!(q.score(&e), Some(0));

        let q2 = Query::new("\u{0301}");
        assert!(q2.is_empty());
    }

    #[test]
    fn ranking_hierarchy_exact_prefix_word_initials_substring_subseq_typo() {
        let q = Query::new("set");
        let exact = Entry::new("set", "", "", "");
        let prefix = Entry::new("Settings", "", "", "");
        let word_start = Entry::new("Reset set", "", "", "");
        let initials = Entry::new("Snap edges together", "", "", "");
        let substring = Entry::new("Preset", "", "", "");
        let subseq = Entry::new("Sheet", "", "", "");
        let typo = Entry::new("sit", "", "", "");

        let s_exact = q.score(&exact).unwrap();
        let s_prefix = q.score(&prefix).unwrap();
        let s_word = q.score(&word_start).unwrap();
        let s_initials = q.score(&initials).unwrap();
        let s_sub = q.score(&substring).unwrap();
        let s_subseq = q.score(&subseq).unwrap();
        let s_typo = q.score(&typo).unwrap();

        assert!(s_exact > s_prefix, "{s_exact} > {s_prefix}");
        assert!(s_prefix > s_word, "{s_prefix} > {s_word}");
        assert!(s_word > s_initials, "{s_word} > {s_initials}");
        assert!(s_initials > s_sub, "{s_initials} > {s_sub}");
        assert!(s_sub > s_subseq, "{s_sub} > {s_subseq}");
        assert!(s_subseq > s_typo, "{s_subseq} > {s_typo}");
    }

    #[test]
    fn benchmark_corpus_top1() {
        let items = catalog();
        let cases = [
            ("symbl", "Symbol"),
            ("smbl", "Symbol"),
            ("nucels", "Nucleus"),
            ("ncls", "Nucleus"),
            ("app icn", "App icon"),
            ("cpact", "Compact"),
            ("dsgn sys", "Design system"),
            ("settigns", "Settings"),
            ("kybd sh", "Keyboard shortcuts"),
            ("exp png", "Export PNG"),
            ("xprt png", "Export PNG"),
            ("slte mv", "Prepare Slate MOV"),
            ("gradent", "Edit gradient"),
            ("accent", "accent"),
            ("ink", "ink"),
            ("zoom sel", "Zoom to selection"),
            ("moodbord", "Moodboard"),
            ("fit", "Fit canvas"),
            ("new proj", "New project"),
            ("vrsons", "Versions"),
        ];
        for (query, expected) in cases {
            let ranked = rank_names(query, &items);
            assert_eq!(
                ranked.first().copied(),
                Some(expected),
                "query {query:?} got {:?}",
                &ranked[..ranked.len().min(5)]
            );
        }
    }

    #[test]
    fn metadata_cross_field_and_title_preference() {
        let items = [
            ("Compact", "Frame · Nucleus · Identity", "", ""),
            ("Layer 01", "Layer · Compact · Nucleus · Identity", "", ""),
            ("Nucleus", "Frame · Identity", "", ""),
        ];
        let ranked = rank_names("compact nuc", &items);
        assert_eq!(ranked, vec!["Compact", "Layer 01"]);
    }

    #[test]
    fn shortcuts_and_aliases() {
        let items = catalog();
        assert_eq!(rank_names("?", &items).first().copied(), Some("Keyboard shortcuts"));
        assert_eq!(rank_names("+", &items).first().copied(), Some("Zoom in"));
        assert_eq!(rank_names("-", &items).first().copied(), Some("Zoom out"));
        assert_eq!(rank_names("ctrl 2", &items).first().copied(), Some("Design system"));
        assert_eq!(rank_names("hotkeys", &items).first().copied(), Some("Keyboard shortcuts"));

        // Title beats alias on equal match quality.
        let alias_vs_title = [
            ("Preferences", "", "", ""),
            ("Settings", "", "", "preferences"),
        ];
        assert_eq!(
            rank_names("preferences", &alias_vs_title),
            vec!["Preferences", "Settings"]
        );
    }

    #[test]
    fn avoids_accidental_weak_matches_in_long_paths() {
        let path_entry = Entry::new(
            "Quarterly report",
            "Recent · /Users/alex/Documents/projects/atomic/workspaces/archive",
            "",
            "",
        );
        // Scattered letters across path segments should not match.
        assert_eq!(Query::new("ucd").score(&path_entry), None);
        assert_eq!(Query::new("cpa").score(&path_entry), None);
        assert_eq!(Query::new("nucels").score(&path_entry), None);
        // Direct segment prefix still works when intentionally searched.
        assert!(Query::new("atomic").score(&path_entry).is_some());
    }

    #[test]
    fn accents_and_non_latin_unicode() {
        let cafe = Entry::new("Café Résumé", "Naïve · Über", "", "");
        assert!(Query::new("cafe").score(&cafe).is_some());
        assert!(Query::new("café").score(&cafe).is_some());
        assert!(Query::new("cafe\u{0301}").score(&cafe).is_some());
        assert!(Query::new("resume").score(&cafe).is_some());
        assert!(Query::new("uber").score(&cafe).is_some());

        let jp = Entry::new("デザインシステム", "レイヤー · 本体", "", "");
        assert!(Query::new("デザイン").score(&jp).is_some());
        assert!(Query::new("システム").score(&jp).is_some());
        assert!(Query::new("レイヤー").score(&jp).is_some());
        assert_eq!(Query::new("設定").score(&jp), None);

        let cyr = Entry::new("Настройки", "", "", "");
        assert!(Query::new("настройки").score(&cyr).is_some());
        assert!(Query::new("настр").score(&cyr).is_some());
    }

    #[test]
    fn untrusted_long_strings_stay_bounded() {
        let huge = "a".repeat(200_000);
        let huge_words = "alpha beta ".repeat(50_000);
        let e = Entry::new(&huge, &huge_words, &huge, &huge);
        let q = Query::new(&huge_words);
        assert!(!q.is_empty());
        assert!(q.score(&e).is_some());
    }

    #[test]
    fn deterministic_scores() {
        let e = Entry::new("Keyboard shortcuts", "Actions", "?", "hotkeys");
        let q = Query::new("kybd sh");
        let first = q.score(&e);
        for _ in 0..100 {
            assert_eq!(q.score(&e), first);
        }
    }

    #[test]
    fn cjk_unspaced_kana_and_fullwidth_matching() {
        // 1-char CJK substring match inside an unspaced word (while 1-char ASCII still requires prefix).
        let bg = Entry::new("背景色", "", "", "");
        assert!(Query::new("色").score(&bg).is_some());
        assert!(Query::new("景").score(&bg).is_some());
        let ascii = Entry::new("bar", "", "", "");
        assert_eq!(Query::new("a").score(&ascii), None);

        // CJK separators (`・`, `、`, `。`, `／`) split words cleanly.
        let jp_sep = Entry::new("設定・キャンバス、レイヤー。書出／PNG", "", "", "");
        assert!(Query::new("キャンバス").score(&jp_sep).is_some());
        assert!(Query::new("レイヤー").score(&jp_sep).is_some());
        assert!(Query::new("png").score(&jp_sep).is_some());

        // Hiragana <-> Katakana folding.
        let jp_sys = Entry::new("デザインシステム", "", "", "");
        assert!(Query::new("でざいん").score(&jp_sys).is_some());
        assert!(Query::new("しすてむ").score(&jp_sys).is_some());

        // Full-width ASCII letters, digits, and punctuation fold to ASCII.
        let fw = Entry::new("ＡＢＣ１２３／Ｔｅｓｔ", "", "", "");
        assert!(Query::new("abc123").score(&fw).is_some());
        assert!(Query::new("test").score(&fw).is_some());
        let ascii_e = Entry::new("Export PNG 2", "", "", "");
        assert!(Query::new("ＥＸＰＯＲＴ　２").score(&ascii_e).is_some());
    }

    #[test]
    fn multilingual_diacritic_and_script_folding() {
        // Greek tonos & final sigma (ς -> σ).
        let gr = Entry::new("Ρυθμίσεις", "", "", "");
        assert!(Query::new("ρυθμισεισ").score(&gr).is_some());
        assert!(Query::new("ρυθμισεις").score(&gr).is_some());

        // Cyrillic ё -> е.
        let ru = Entry::new("Ёлка и Слой", "", "", "");
        assert!(Query::new("елка").score(&ru).is_some());

        // Vietnamese double-diacritics.
        let vi = Entry::new("Thiết kế giao diện", "", "", "");
        assert!(Query::new("thiet ke").score(&vi).is_some());
        assert!(Query::new("giao dien").score(&vi).is_some());

        // Arabic harakat, alef variants, ta-marbuta.
        let ar = Entry::new("إِعْدَادَات الصُّورَة", "", "", "");
        assert!(Query::new("اعدادات").score(&ar).is_some());
        assert!(Query::new("الصوره").score(&ar).is_some());

        // Hebrew niqqud.
        let he = Entry::new("שָׁלוֹם עוֹלָם", "", "", "");
        assert!(Query::new("שלום").score(&he).is_some());
        assert!(Query::new("עולם").score(&he).is_some());
    }

    #[test]
    fn intra_token_separator_tolerance_and_divider_whole_query_bonus() {
        let tok = Entry::new("on_accent", "#e85d04 · Identity", "", "");
        assert!(Query::new("on-accent").score(&tok).is_some());
        assert!(Query::new("on/accent").score(&tok).is_some());
        assert!(Query::new("on.accent").score(&tok).is_some());

        // Divider-stripped whole_query_bonus lets "settings canvas" strongly prefer "Settings · Canvas".
        let divider_entry = Entry::new("Settings · Canvas", "", "", "");
        let plain_other = Entry::new("Settings for main canvas", "", "", "");
        let q = Query::new("settings canvas");
        let s_div = q.score(&divider_entry).unwrap();
        let s_other = q.score(&plain_other).unwrap();
        assert!(s_div > s_other + 1_500, "{s_div} should get whole_query_bonus over {s_other}");
    }

    #[test]
    fn acronym_backtracking_handles_ambiguous_prefixes() {
        let sys_settings = Entry::new("System · Settings", "", "", "");
        assert!(Query::new("syss").score(&sys_settings).is_some());

        let save_ver = Entry::new("Save version", "", "", "");
        assert!(Query::new("savv").score(&save_ver).is_some());

        // Adversarial repeated characters stay bounded and deterministic.
        let rep = Entry::new("aaaa aaaa aaaa aaaa aaaa", "", "", "");
        assert!(Query::new("aaaaaaaaaaaa").score(&rep).is_some());
    }

    #[test]
    fn ascii_fast_path_preserves_camel_case_and_paths() {
        let e = Entry::new("ExportSVGFrame", "Recent · /a/b/c/file", "", "");
        assert!(matches!(e.name.text, TextBuf::Ascii(_)));
        assert!(e.detail.is_path_like);
        assert!(Query::new("svg").score(&e).is_some());
        assert!(Query::new("esf").score(&e).is_some());
    }
}
