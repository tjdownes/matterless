// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! The worst formulas the reviews of RaTeX found (docs/decisions.md). The numbers in the comments are without the limits of the parser.

const MAX_SOURCE: usize = 4_000;

/// Formulas that nest, expand, repeat or grow as far as they can.
pub fn hostile() -> Vec<(&'static str, String)> {
    let fill = |piece: &str| piece.repeat(MAX_SOURCE / piece.len());
    let nest = |open: &str, close: &str, n: usize| format!("{}x{}", open.repeat(n), close.repeat(n));
    vec![
        ("letters", fill("x")),
        ("boxes", fill(r"\boxed{x}")),
        ("fractions", fill(r"\frac{a}{b}")),
        ("roots", fill(r"\sqrt x")),
        ("table", format!(r"\begin{{matrix}}{}\end{{matrix}}", fill(r"&\\").get(..3000).unwrap())),
        ("grid", format!(r"\begin{{matrix}}{}\end{{matrix}}", (r"\cong&".repeat(12) + r"\\").repeat(52))),
        ("frames", format!(r"\begin{{matrix}}{}\end{{matrix}}", (r"\boxed{\hat x}&".repeat(8) + r"\\").repeat(29))),
        ("colours", format!("{}{}", r"\colorbox{red}{\rule{30em}{30em}}\kern-31em".repeat(80), "x")),
        ("wide arrows", r"\xrightarrow{\rule{90em}{1em}}\\".repeat(40)),
        ("dashes", dashes()),
        ("bold", format!("{}{}{}", r"\pmb{".repeat(15), "x".repeat(500), "}".repeat(15))),
        ("doubling", format!(r"\def\a{{xx}}{}\z", ('b'..='z').map(|c| format!(r"\def\{c}{{\{p}\{p}}}", p = (c as u8 - 1) as char)).collect::<String>())),
        ("loop", r"\def\a{\a\a}\a".into()),
        ("deep groups", nest("{", "}", 1900)),
        ("deep fractions", nest(r"\frac{", "}{y}", 390)),
        ("deep roots", nest(r"\sqrt{", "}", 500)),
        ("deep left", nest(r"\left(", r"\right)", 250)),
        ("deep powers", nest("x^{", "}", 900)),
        ("open groups", fill("{")),
        ("huge rule", r"\rule{99999em}{99999em}".into()),
        ("endless number", format!(r"\rule{{{}em}}{{1em}}", "9".repeat(400))),
        ("far away", r"\raisebox{1e9em}{x}\hspace{-99999em}x\kern{99999999em}".into()),
        ("not a number", r"\color[rgb]{nan,inf,-1}x".into()),
        // the number of columns drove a loop: 26 GB, or the end of the app
        ("columns", r"\begin{alignat}{99999999}x\end{alignat}".into()),
        ("more columns", r"\begin{alignat}{9999999999}x\end{alignat}".into()),
        ("columns that overflow", r"\begin{alignat}{9223372036854775808}x\end{alignat}".into()),
        ("columns *", r"\begin{alignat*}{3000000}x\end{alignat*}".into()),
        ("columns, unclosed", r"\begin{alignat}{3000000}x".into()),
        ("columns, name from a macro", r"\def\q{gnat}\begin{ali\q}{3000000}x\end{alignat}".into()),
        ("columns, begin renamed", r"\let\b\begin\b{alignat}{3000000}x\end{alignat}".into()),
        ("columns, digits from macros", r"\def\n{000}\begin{alignat}{3\n\n}x\end{alignat}".into()),
        ("columns, in a macro", r"\def\b#1{\begin{#1}}\b{alignedat}{3000000}x\end{alignedat}".into()),
        ("columns, often", r"\begin{alignat}{100}x\end{alignat}".repeat(110)),
        // long paths: 1.3 GB
        ("braces", many(r"\overbrace x", 269, 80)),
        ("braces below", many(r"\underbrace x", 200, 80)),
        ("long arrows", many(r"\xrightarrow x", 200, 80)),
        ("long arrows 2", many(r"\xtofrom x", 200, 80)),
        ("arrows above", many(r"\overleftrightarrow x", 142, 3)),
        ("arrows below", many(r"\underleftrightarrow x", 60, 3)),
        ("wide hats", many(r"\widehat{xx}", 200, 30)),
        ("bold copies", many(r"\pmb x", 300, 30)),
        // more than 10 s, or without an end
        ("digits", format!(r"\kern{}em", "9".repeat(3900))),
        ("digits from macros", format!(r"\def\a{{{}}}\kern{}em", "9".repeat(1000), r"\a".repeat(90))),
        ("diagrams in diagrams", nested(25, r"\begin{CD}A@>\@>>B\end{CD}")),
        ("fewer diagrams", nested(14, r"\begin{CD}A@>\@>>B\end{CD}")),
        ("diagrams, vertical", nested(25, r"\begin{CD}A\\@V\@V\@V\\B\end{CD}")),
        ("middle", r"\left(\middle|".repeat(31) + "x" + &r"\right)".repeat(31)),
        ("ligatures", format!(r"\def\a{{{}}}\text{{{}}}", "-".repeat(2000), r"\a".repeat(40))),
        ("small raised letters", format!(r"\def\a{{{}}}x{}", "\u{b2}".repeat(1000), r"\a".repeat(30))),
        ("long arguments", format!(r"\def\a#1{{\b{{#1x}}}}\def\b#1{{\a{{#1x}}}}\a{{{}}}", "x".repeat(3000))),
        ("layers", format!(r"\color{{#ff000080}}\def\b{{\rule{{40em}}{{40em}}\kern-40em}}{}", r"\b".repeat(430))),
        // tall and thin: no area, but 947 MB in the rasterizer
        ("tall bars", nest_in(r"\pmb{", "}", 10, r"\left|\rule{0em}{58em}\middle|\!\!\!\right|")),
        ("tall bars, drawn", nest_in(r"\pmb{", "}", 10, r"\left|\rule{0em}{50em}\middle|\!\!\!\right|")),
        ("tall brackets", nest_in(r"\pmb{", "}", 11, r"\left[\rule{0em}{110em}\right]")),
        ("thin rules", nest_in(r"\pmb{", "}", 9, &r"\rule{.1em}{58em}\!".repeat(3))),
        // copied or written out again for every level: up to 526 ms and 151 MB
        ("middles", inside(r"\left(\middle|", r"\right)", 30)),
        ("middles in groups", inside(r"\left({\middle|}", r"\right)", 30)),
        ("middles in fractions", inside(r"\left(\frac{\middle|}{}", r"\right)", 30)),
        ("long links", format!(r"\def\u{{\href{{\verb|{}|}}{{}}}}\def\v{{{}}}{}", "x".repeat(900), r"\u".repeat(20), nest_in(r"\left(\middle|", r"\right)", 30, &r"\v".repeat(13)))),
        ("texts in texts", inside(r"\text{", "}", 30)),
        ("styles in styles", inside(r"\htmlStyle{font-weight:bold}{", "}", 30)),
        ("proofs in proofs", inside(r"\begin{prooftree}\AxiomC{", r"\end{prooftree}", 30).replace(r"\end", r"}\end")),
        ("empty arrays", empty_arrays(r"\text{", "}", 29, 32)),
        ("empty arrays, slow", empty_arrays(r"{\textcolor{red}{", r"\over x}}", 15, 34)),
        ("tall braces", nest_in(r"\pmb{", "}", 6, r"\left\{\begin{matrix}\\[45em]\\\end{matrix}\middle\{\!\!\!\right\}")),
        ("bars in bold", format!(r"\def\b{{{}}}\pmb{{{}}}", r"\Bigg\|".repeat(240), r"\b ".repeat(16))),
        ("accents on accents", format!(r"\def\b{{{}}}{}", format!("a{}", "\u{301}".repeat(30)).repeat(28), r"\b ".repeat(300))),
        ("overs", format!(r"\def\b{{{}}}{}", "a\u{301}\u{301}\u{301}\u{301}".repeat(160), nest_in("{", r"\over x}", 30, &r"\b ".repeat(56)))),
    ]
}

pub fn nest_in(open: &str, close: &str, n: usize, body: &str) -> String {
    format!("{}{body}{}", open.repeat(n), close.repeat(n))
}

/// 200 columns for 35 bytes, `10 * m` times inside n levels.
pub fn empty_arrays(open: &str, close: &str, n: usize, m: usize) -> String {
    format!(r"\def\b{{{}}}{}", r"\begin{alignat*}{100}\end{alignat*}".repeat(10), nest_in(open, close, n, &r"\b ".repeat(m)))
}

/// 7000 letters inside n levels.
pub fn inside(open: &str, close: &str, n: usize) -> String {
    format!(r"\def\b{{{}}}{}", "y".repeat(1000), nest_in(open, close, n, &r"\b ".repeat(7)))
}

/// Dashed rules of about a million dashes.
pub fn dashes() -> String {
    format!(r"\begin{{array}}{{{}}}{}\\[900em]y\end{{array}}", ":c".repeat(400), "&".repeat(399))
}

/// `piece` n times in a macro that is used m times.
pub fn many(piece: &str, n: usize, m: usize) -> String {
    format!(r"\def\b{{[{}]}}{}", piece.repeat(n), r"\b ".repeat(m))
}

/// Each of n macros is `body` with the next one in the places marked `\@`.
pub fn nested(n: usize, body: &str) -> String {
    ('a'..='y').skip(25 - n).map(|c| format!(r"\def\{c}{{{}}}", body.replace(r"\@", &format!(r"\{}", (c as u8 + 1) as char)))).collect::<String>() + &format!(r"\def\z{{x}}\{}", (b'z' - n as u8) as char)
}
