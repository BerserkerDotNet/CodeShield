use crate::protocol::{FileTokens, Reason, Request, Token, Tokens};
use std::{collections::BTreeSet, path::Path};

pub fn lex(source: &str) -> Vec<Token> {
    let mut offset = 0;
    let mut utf16_offset = 0;
    let (mut line, mut column) = (1, 1);
    let mut result = Vec::new();
    for token in rustc_lexer::tokenize(source) {
        let length = token.len as usize;
        let text = &source[offset..offset + length];
        let (start_line, start_column) = (line, column);
        for ch in text.chars() {
            if ch == '\n' {
                line += 1;
                column = 1;
            } else {
                column += ch.len_utf16();
            }
        }
        if !matches!(
            token.kind,
            rustc_lexer::TokenKind::Whitespace
                | rustc_lexer::TokenKind::LineComment { .. }
                | rustc_lexer::TokenKind::BlockComment { .. }
        ) {
            result.push(Token {
                kind: format!("rust:{:?}", std::mem::discriminant(&token.kind)),
                text: text.into(),
                line: start_line,
                column: start_column,
                end_line: line,
                end_column: column.saturating_sub(1).max(1),
                offset: utf16_offset,
            });
        }
        offset += length;
        utf16_offset += text.encode_utf16().count();
    }
    result
}

pub fn code_lines(tokens: &[Token], first: usize, last: usize) -> usize {
    tokens
        .iter()
        .flat_map(|t| t.line..=t.end_line)
        .filter(|line| *line >= first && *line <= last)
        .collect::<BTreeSet<_>>()
        .len()
}

pub fn tokenize(request: &Request) -> Tokens {
    let mut result = Tokens::default();
    for file in &request.files {
        match std::fs::read_to_string(Path::new(&request.root).join(file)) {
            Ok(text) => result.files.push(FileTokens {
                path: file.clone(),
                tokens: lex(text.trim_start_matches('\u{feff}')),
            }),
            Err(error) => result.failures.push(Reason::new(
                "UNREADABLE_SOURCE",
                format!("Cannot tokenize {file}: {error}"),
            )),
        }
    }
    result.files.sort_by(|a, b| a.path.cmp(&b.path));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn c_string_literals_remain_single_exact_tokens() {
        let tokens = lex("c\"hello\" cr#\"raw\"#");
        assert_eq!(
            tokens
                .iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<_>>(),
            ["c\"hello\"", "cr#\"raw\"#"]
        );
    }

    #[test]
    fn exact_tokens_ignore_comments_but_preserve_raw_strings_and_unicode() {
        let left = lex("fn f<'a>() { /* ignored */ let café = r#\"hello\nworld\"#; }\r\n");
        let right = lex("fn f<'a>() { let café = r#\"hello\nworld\"#; }");
        assert_eq!(
            left.iter().map(|t| (&t.kind, &t.text)).collect::<Vec<_>>(),
            right.iter().map(|t| (&t.kind, &t.text)).collect::<Vec<_>>()
        );
        assert_eq!(code_lines(&left, 1, usize::MAX), 2);
    }
}
