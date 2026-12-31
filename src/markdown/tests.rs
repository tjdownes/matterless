// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

use super::*;

fn prep(text: &str) -> String {
    prepare(text, &Known::default())
}

fn has_image(text: &str) -> bool {
    Parser::new_ext(text, opts()).any(|e| matches!(e, Event::Start(Tag::Image { .. })))
}

#[test]
fn the_opener_gets_the_normalised_address() {
    assert_eq!(opener_url("https://example.com/a b").as_deref(), Some("https://example.com/a%20b"));
    assert_eq!(opener_url("ht\ttps://exa\nmple.com/\tx").as_deref(), Some("https://example.com/x"));
    assert_eq!(opener_url("\u{1}\u{2} https://example.com").as_deref(), Some("https://example.com/"));
    assert_eq!(opener_url("HTTPS://EXAMPLE.com").as_deref(), Some("https://example.com/"));
    assert_eq!(opener_url("javascript:alert(1)"), None);
    assert_eq!(opener_url("https://a@evil.example/"), None);
}

#[test]
fn a_header_is_reduced_to_its_text() {
    assert_eq!(text_of("Status: [**Build** ok](https://ci.example/a_b) | `v1.2`\n- one\n- two").split_whitespace().collect::<Vec<_>>().join(" "), "Status: Build ok | v1.2 one two");
    assert_eq!(text_of("a_b <b> 5 < 6 https://x.example/a_b").trim(), "a_b <b> 5 < 6 https://x.example/a_b", "nothing typed is lost");
}

#[test]
fn readable_text_drops_the_marks_and_never_a_destination() {
    assert_eq!(readable("**Open** a [ticket](https://t.example/new)\nnow\n\n3. one\n4. `two`\n\n![logo](https://i.example/a.png)"), "Open a ticket (https://t.example/new)\nnow\n3. one\n4. two\nlogo (https://i.example/a.png)");
    assert_eq!(readable("see https://x.example/a_b and <https://y.example/>"), "see https://x.example/a_b and https://y.example/", "an address is not said twice");
    assert_eq!(readable("[https://good.example](https://evil.example)"), "https://good.example (https://evil.example)");
}

#[test]
fn readable_text_keeps_what_would_change_the_meaning() {
    for typed in ["Status\n: approved", "~~not~~ approved", "[x] done [ ] open", "Signed[^1]\n[^1]: not by me", "> I approve\n> [this](https://a.example)", "> - one", "a\n---\nb"] {
        let want = match typed {
            "> I approve\n> [this](https://a.example)" => "> I approve\n> this (https://a.example)",
            "> - one" => "> • one",
            "a\n---\nb" => "a\nb", // a heading, not a rule
            t => t,
        };
        assert_eq!(readable(typed), want, "{typed:?}");
    }
    assert_eq!(readable("- [x] ship\n- [ ] tell"), "• [x] ship\n• [ ] tell");
    assert_eq!(readable("a\n\n***\n\nb"), "a\n---\nb");
}

#[test]
fn plain_text_skips_markdown() {
    assert!(is_plain("just a normal message, with punctuation. Really?"));
    assert!(!is_plain("some *bold* text"));
    assert!(!is_plain("see https://example.com"));
    assert!(!is_plain("lunch :pizza:"));
    assert!(!is_plain("hi @tj")); // a name may need highlighting
    assert!(!is_plain("todo:\n- one\n- two"));
    assert!(!is_plain("steps\n1. first"));
    assert!(is_plain(&"x".repeat(MAX_RICH + 1)) && is_plain(&format!("*{}*", "x".repeat(MAX_RICH)))); // too long for rich layout
}

#[test]
fn emoji_shortcodes_are_replaced_outside_code_and_urls_only() {
    assert_eq!(prep("hi :smile: there"), "hi 😄 there");
    assert_eq!(prep(":+1:"), "👍");
    assert_eq!(prep("`:smile:` stays"), "`:smile:` stays");
    assert_eq!(prep("``:smile:`` stays"), "``:smile:`` stays");
    assert_eq!(prep("```\n:smile:\n```"), "```\n:smile:\n```");
    assert_eq!(prep("time 10:30:45 ok :notanemoji: :"), "time 10:30:45 ok :notanemoji: :");
    assert_eq!(prep("[x](https://a.example/:tada:) and <https://b.example/:tada:>"), "[x](https://a.example/:tada:) and <https://b.example/:tada:>");
    assert_eq!(prep("(:tada:)"), "(:tada:)"); // right after "(" is treated as a link target, so left as typed
    assert_eq!(prep("(see :tada:)"), "(see 🎉)");
}

#[test]
fn server_emoji_become_pictures_only_in_plain_text() {
    let shown = |t: &str| {
        let p = prep(t);
        let spots = emoji_spots(&p, |n| n == "party_parrot" || n == "zz");
        pictured(&p, &spots, |n| Some(format!("ml-emoji://{n}")))
    };
    assert_eq!(shown("hi :party_parrot:!"), "hi ![:party\\_parrot:](ml-emoji://party_parrot)!");
    assert_eq!(shown(":zz::zz:").matches("ml-emoji").count(), 2);
    assert_eq!(shown("**:zz:** and *:zz:*").matches("ml-emoji").count(), 2);
    for t in ["`:zz:`", "```\n:zz:\n```", "[:zz:](https://x.example)", "<https://x.example/:zz:>", "x:zz: 10:zz:", "\\:zz:", ":nope:", "[r]: https://x.example/ \":zz:\""] {
        assert_eq!(shown(t), prep(t), "{t:?}");
    }
    // only the ones that are ready are replaced
    let p = prep(":zz: :party_parrot:");
    let spots = emoji_spots(&p, |_| true);
    assert_eq!(pictured(&p, &spots, |n| (n == "zz").then(|| "ml-emoji://1".into())), "![:zz:](ml-emoji://1) :party_parrot:");
    assert_eq!(emoji_spots(&":zz: ".repeat(500), |_| true).len(), 64);
}

#[test]
fn pictures_never_add_links_or_foreign_images() {
    let pieces = [":zz:", "!", "[", "]", "(https://x.example/a.png)", "[r]", ":", " ", "\n", "`", "*", "_", "\\", "<", ">", "\"", "[r]: u", "![a](https://x.example/a.png)", "|", "- "];
    let mut seed = 11u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let mut replaced = 0;
    for _ in 0..20000 {
        let t: String = (0..(next() % 10 + 1)).map(|_| pieces[next() % pieces.len()]).collect();
        let p = prep(&t);
        let spots = emoji_spots(&p, |n| n == "zz");
        // any subset may be ready
        let mut i = 0;
        let out = pictured(&p, &spots, |_| {
            i += 1;
            (next() % 3 != 0).then(|| format!("ml-emoji://{i}"))
        });
        let (links, images) = targets(&out);
        replaced += images.len();
        assert!(images.iter().all(|u| u.starts_with("ml-emoji://")), "{t:?} -> {out:?}");
        assert_eq!(links, targets(&p).0, "{t:?} -> {out:?}");
    }
    assert!(replaced > 1000, "{replaced}");
}

#[test]
fn newlines_become_hard_breaks_but_code_is_untouched() {
    assert_eq!(prep("a\nb"), "a  \nb");
    assert_eq!(prep("a\r\nb"), "a  \nb"); // CRLF
    assert_eq!(prep("a\n\nb"), "a\n\nb");
    assert_eq!(prep("```\nx\ny\n```"), "```\nx\ny\n```");
    assert_eq!(prep("before\n```\nx\n```\nafter"), "before\n```\nx\n```\nafter");
    assert_eq!(prep("    code1\n    code2"), "    code1\n    code2"); // indented code
}

#[test]
fn no_message_can_contain_an_image_after_prep() {
    let attacks = [
        "![cat](https://x.example/cat.png)",
        "!![a](https://x.example/a.png)",
        "!!![a](https://x.example/a.png)",
        "`![a](https://x.example/a.png)",
        "    ```\n![a](https://x.example/a.png)",
        "``` `\n![a](https://x.example/a.png)\n```",
        "![a][ref]\n\n[ref]: https://x.example/a.png",
        "![][ref]\n\n[ref]: file:///etc/passwd",
        "![](file:///etc/passwd)",
        "[![badge](https://x.example/b.png)](https://x.example)",
        "![a ![b](https://x.example/b.png)](https://x.example/a.png)",
        "text ![a](u) more ![b](v)",
        "- ![a](https://x.example/a.png)",
        "[ref]:pizza:![cat](https://x.example/cat.png)+",
        "[a]:x:![a](https://x.example/a.png)",
        "[a]:smile:![a][ref]\n\n[ref]: https://x.example/a.png",
        "> ![a](https://x.example/a.png)",
    ];
    for a in attacks {
        let out = prep(a);
        assert!(!has_image(&out), "image survived: {a:?} -> {out:?}");
    }
}

#[test]
fn emoji_replacement_cannot_bring_an_image_back() {
    let out = prep("[ref]:pizza:![cat](https://x.example/cat.png)+");
    assert!(!has_image(&out), "{out:?}");
    assert!(out.contains('🍕')); // the emoji still happened, and the image is a link
}

#[test]
fn image_addresses_are_found_for_click_to_load() {
    assert_eq!(image_urls("![a](https://x.example/a.png) [![b](https://y.example/b.png)](https://y.example)", "https://chat.example.com/sub"), ["https://x.example/a.png", "https://y.example/b.png"]);
    assert_eq!(image_urls("![r][i]\n\n[i]: https://x.example/r.png", "https://chat.example.com/sub"), ["https://x.example/r.png"]);
    // as a server with an image proxy rewrites it
    assert_eq!(image_urls("![a](https://chat.example.com/sub/api/v4/image?url=https%3A%2F%2Fx.example%2Fa.png%3Fs%3D1)", "https://chat.example.com/sub"), ["https://x.example/a.png?s=1"]);
    for t in ["`![a](https://x.example/a.png)`", "```\n![a](https://x.example/a.png)\n```", "[a](https://x.example/a.png)", "![a](file:///etc/passwd)", "![a](data:image/png;base64,AA==)", "![a](/api/v4/files/x)", "![a](https://u@x.example/a.png)", "![a](https://chat.example.com/sub/api/v4/image?url=file%3A%2F%2F%2Fx)"] {
        assert!(image_urls(t, "https://chat.example.com/sub").is_empty(), "{t:?}");
    }
    let many: String = (0..20).map(|i| format!("![a](https://x.example/{i}.png) ![a](https://x.example/{i}.png)")).collect();
    assert_eq!(image_urls(&many, "").len(), MAX_IMAGES);
}

#[test]
fn an_image_link_goes_to_the_image_and_not_to_the_servers_proxy() {
    let prep = |t: &str| prepare(t, &Known { server: "https://chat.example.com/sub/".into(), ..Default::default() });
    let links = |t: &str| targets(&prep(t)).0;
    // the same shape on another site, or elsewhere on this one, is a link like any other
    for u in ["https://evil.example/sub/api/v4/image?url=https%3A%2F%2Fx.example%2F", "https://chat.example.com/x/sub/api/v4/image?url=https%3A%2F%2Fx.example%2F", "http://chat.example.com/sub/api/v4/image?url=https%3A%2F%2Fx.example%2F"] {
        assert_eq!(links(&format!("![a]({u})")), [u]);
    }
    let proxied = |u: &str| format!("https://chat.example.com/sub/api/v4/image?url={}", url::form_urlencoded::byte_serialize(u.as_bytes()).collect::<String>());
    for u in ["https://x.example/a.png", "https://x.example/a.png?s=1&lt=2&amp;b=3", "https://x.example/a_b_c*d*.png"] {
        let m = proxied(u);
        assert_eq!(links(&format!("see ![a cat]({m} \"title\") there")), [u]);
        assert_eq!(links(&format!("![a cat][r]\n\n[r]: {m}")), [u], "by reference");
    }
    assert_eq!(links(&format!("![a]({})", proxied("https://x.example/a(1)\\b).png?q=\\)"))), ["https://x.example/a%281%29/b%29.png?q=%5C%29"], "cannot end the link early");
    let odd = prep(&format!("![<b>x</b> `c` [y] ![in]({m}) z]({m}) ![]({m})", m = proxied("https://x.example/a.png")));
    assert!(!has_image(&odd) && targets(&odd).0.len() == 2 && odd.ends_with("[image](https://x.example/a.png)"), "{odd}");
    assert!(!odd.contains("api/v4/image"), "{odd}");
    // the words are checked against the real site, and what is no web address stays as it came
    assert_eq!(disguised_links(&prep(&format!("![https://bank.com]({})", proxied("https://evil.example/a.png")))).len(), 1);
    assert!(links(&format!("![a]({})", proxied("javascript:alert(1)")))[0].starts_with("https://chat.example.com/"));
}

#[test]
fn images_become_visible_links_and_code_is_left_alone() {
    assert_eq!(prep("look ![cat](https://x.example/cat.png) here"), "look [cat](https://x.example/cat.png) here");
    assert_eq!(prep("![](https://x.example/a.png)"), "[image](https://x.example/a.png)");
    assert_eq!(prep("```\n![a](b)\n```"), "```\n![a](b)\n```");
    assert_eq!(prep("`![a](b)`"), "`![a](b)`");
}

fn quick(f: impl FnOnce() -> String) -> String {
    let t = std::time::Instant::now();
    let out = f();
    // a quadratic blow-up takes minutes; 10 s leaves room for a loaded CI runner (Windows once took 2.2 s)
    assert!(t.elapsed().as_secs_f32() < 10.0, "too slow: {:?}", t.elapsed());
    out
}

#[test]
fn supported_constructs_pass_through_unchanged() {
    for s in ["# Title", "~~gone~~ **b** *i*", "- [ ] a\n- [x] b", "> quote", "1. a\n2. b", "---", "<https://a.example>", "```rust\nfn main() {}\n```"] {
        assert!(!too_complex(s), "{s}");
    }
    let table = "| a | b |\n|---|---|\n| 1 | 2 |";
    // the hard-break spaces added to each row must not stop it being a table
    assert!(Parser::new_ext(&prep(table), opts()).any(|e| matches!(e, Event::Start(Tag::Table(_)))));
    assert!(Parser::new_ext(&prep("- [ ] a\n- [x] b"), opts()).any(|e| matches!(e, Event::TaskListMarker(true))));
    assert_eq!(prep("- [ ] a\n- [x] b"), "- [ ] a  \n- [x] b"); // task markers survive (hard break after the first line)
    assert_eq!(prep("```rust\nfn main() {}\n```"), "```rust\nfn main() {}\n```");
}

#[test]
fn depth_limit_counts_levels_not_items() {
    let list = |n: usize| (0..n).map(|i| format!("{}- x", "  ".repeat(i))).collect::<Vec<_>>().join("\n");
    let quote = |n: usize| format!("{} q", "> ".repeat(n));
    for n in [5, 6, 10, 12] {
        assert!(!too_complex(&list(n)), "list {n}");
        assert!(!too_complex(&quote(n)), "quote {n}");
    }
    for n in [13, 20] {
        assert!(too_complex(&list(n)), "list {n}");
        assert!(too_complex(&quote(n)), "quote {n}");
    }
    assert!(!prep(&list(6)).starts_with("```"));
    assert!(prep(&list(13)).starts_with("```"));
}

#[test]
fn trailing_backslash_is_not_given_spaces() {
    assert_eq!(prep("a\\\nb"), "a\\\nb");
    assert_eq!(prep("a\\\\\nb"), "a\\\\  \nb"); // escaped backslash: a normal line, gets the break
}

#[test]
fn hostile_nesting_and_tables_become_a_code_block() {
    let quotes = format!("{} deep", ">".repeat(5000));
    let nested = (0..200).map(|i| format!("{}- x", "  ".repeat(i))).collect::<Vec<_>>().join("\n");
    let wide = format!("{}\n{}\n{}", "|a".repeat(2000) + "|", "|-".repeat(2000) + "|", "|b".repeat(2000) + "|");
    let big = format!("|a|b|\n|-|-|\n{}", "|1|2|\n".repeat(2000));
    for a in [quotes, nested, wide, big] {
        let out = quick(|| prep(&a));
        assert!(out.starts_with("```\n") && out.ends_with("\n```"), "{:?}", &out[..40.min(out.len())]);
        assert!(!too_complex(&out));
    }
}

#[test]
fn code_block_fence_outgrows_backticks_inside() {
    let out = as_code_block("a ```` b");
    assert!(out.starts_with("`````\n") && out.ends_with("\n`````"));
    assert!(!has_image(&as_code_block("![a](https://x.example/a.png)")));
}

#[test]
fn pathological_inputs_stay_fast() {
    let inputs = [
        "`".repeat(1_000_000),
        "``` ".repeat(250_000),
        "*".repeat(1_000_000),
        "[".repeat(500_000),
        "![".repeat(300_000),
        "_a".repeat(400_000),
        "| a ".repeat(200_000),
        "- [ ] ".repeat(100_000),
        "> ".repeat(300_000),
        "<".repeat(500_000),
        ":a".repeat(500_000),
    ];
    for a in &inputs {
        let out = quick(|| prep(a));
        assert!(!has_image(&out));
    }
    // messages that reach the viewer are at most MAX_RICH characters, so also try a few at that size with the stricter whole-pipeline check
    for a in ["[a](u) ".repeat(1000), "![a](u)".repeat(1000), "a\n".repeat(4000), "- a\n".repeat(2000)] {
        quick(|| prep(&a));
    }
}

#[test]
fn long_messages_fold() {
    assert!(!should_fold(&"x".repeat(700)));
    assert!(should_fold(&"x".repeat(701)));
    assert!(should_fold(&"a\n".repeat(20)));
    assert!(!should_fold("short"));
}

#[test]
fn only_plain_web_links_may_be_opened() {
    assert!(safe_url("https://example.com/path?q=1"));
    assert!(safe_url("http://example.com"));
    for bad in ["file:///Applications/Calculator.app", "javascript:alert(1)", "ssh://host", "mailto:a@b.c", "https://trusted.com@evil.example/", "not a url", "slack://open"] {
        assert!(!safe_url(bad), "{bad}");
    }
}

fn known() -> Known {
    Known { named: vec![],
        users: Rc::new(["tj", "bob", "ann_lee", "tj.smith"].map(String::from).into()),
        me: "tj".into(),
        channels: Rc::new(["town-square", "dev_ops"].map(String::from).into()),
        server: "https://chat.example.com".into(),
        team: "main".into(),
    }
}

fn styled(t: &str) -> String {
    prepare(t, &known())
}

#[test]
fn hashtags_become_search_links_only_where_they_are_hashtags() {
    let k = Known::default(); // no names known: tags are still linked
    assert_eq!(styled_names("#bug and (#v1.2), #été.", &k), "[#bug](ml-tag:bug) and ([#v1.2](ml-tag:v1.2)), [#été](ml-tag:été).");
    assert_eq!(styled_names("_#dev_ops_", &k), "_[#dev\\_ops](ml-tag:dev_ops)_");
    for plain in ["#ab", "#123", "# heading", "a#bug", "https://x.example/#anchor", "https://x.example/(#anchor)", "see http://x.example/a_#anchor", "WWW.x.example/?q='#anchor", "`#code`", "```\n#code\n```", "[#no](https://x.example)", "&#39;"] {
        assert_eq!(styled_names(plain, &k), plain);
    }
    assert!(prepare("#bug", &k).contains("ml-tag:bug"));
}

#[test]
fn a_channel_the_server_names_with_the_message_is_a_link_to_this_server() {
    let props = crate::priority::PostProps::from_json(&serde_json::json!({"channel_mentions": {
        "plans": {"display_name": "Plans", "team_name": "ops"}, "bad": {"team_name": "../x"}, "odd": 7, "town-square": {"team_name": "other"}}}));
    let k = Known { named: props.channels, users: Rc::default(), channels: Rc::new(["town-square".to_string()].into()), server: "https://chat.example.com".into(), team: "team".into(), me: String::new() };
    assert_eq!(prepare("see ~Plans.", &k), "see [\\~Plans](https://chat.example.com/ops/channels/plans).");
    assert_eq!(prepare("~town-square", &k), "[\\~town-square](https://chat.example.com/team/channels/town-square)", "the one I am in");
    for t in ["~bad", "~odd", "~other", "`~plans`"] {
        assert_eq!(prepare(t, &k), t);
    }
    assert_eq!(prepare("~plans", &Known { named: vec![], ..k }), "~plans");
}

#[test]
fn each_word_is_checked_for_an_address_once() {
    let text = format!("{} https://x.example/{} ok #yes", "(#aaa".repeat(3000), "(#bbb".repeat(3000));
    CHUNKS_READ.with(|n| n.set(0));
    let out = prepare(&text, &Known::default());
    assert_eq!(CHUNKS_READ.with(|n| n.get()), 3);
    assert_eq!(out.matches("ml-tag:aaa").count(), 3000);
    assert!(!out.contains("ml-tag:bbb") && out.contains("ml-tag:yes"));
    // only what follows the marker is inside the address
    assert!(prepare("(#abc)www.x.example", &Known::default()).contains("ml-tag:abc"));
}

#[test]
fn a_handwritten_tag_link_cannot_search_for_anything_else() {
    let ctx = eframe::egui::Context::default();
    ctx.begin_pass(Default::default());
    for dest in ["ml-tag:from:bob", "ml-tag:a b c", "ml-tag:x", "ml-tag:good_one", "https://example.com/"] {
        ctx.output_mut(|o| o.commands.push(eframe::egui::OutputCommand::OpenUrl(eframe::egui::OpenUrl::new_tab(dest))));
    }
    assert_eq!(take_tags(&ctx), ["good_one"]);
    assert_eq!(ctx.output(|o| o.commands.len()), 1, "only the web link is left");
    ctx.end_pass().textures_delta.clear();
}

#[test]
fn known_names_become_links_and_mine_is_bold() {
    assert_eq!(styled("hi @bob"), "hi [@bob](ml-user:bob)");
    assert_eq!(styled("hi @BOB!"), "hi [@BOB](ml-user:bob)!");
    assert_eq!(styled("@tj look"), "[**@tj**](ml-me:tj) look");
    assert_eq!(styled("ping @here and @channel, @all"), "ping [@here](ml-me:here) and [@channel](ml-me:channel), [@all](ml-me:all)");
    assert_eq!(styled("(@ann_lee)"), "([@ann\\_lee](ml-user:ann_lee))");
    assert_eq!(styled("thanks @bob."), "thanks [@bob](ml-user:bob).");
    for address in ["https://x.example/a_@bob", "https://x.example/(@bob)", "www.x.example/_~town-square"] {
        assert_eq!(styled(address), address, "a name in a bare address belongs to it");
    }
    assert_eq!(styled("https://x.example/a @bob"), "https://x.example/a [@bob](ml-user:bob)");
    assert_eq!(styled("**@bob**"), "**[@bob](ml-user:bob)**");
    assert_eq!(styled("@tj.smith and @tj"), "[@tj.smith](ml-user:tj.smith) and [**@tj**](ml-me:tj)");
}

#[test]
fn unknown_or_embedded_names_are_left_alone() {
    for t in ["@nobody here", "mail me at bob@bob.example", "https://medium.com/@bob", "a@bob", "@tjohnson", "@tj.", "x~town-square", "@@bob", "5 @ 3"] {
        let out = styled(t);
        if t == "@tj." {
            assert_eq!(out, "[**@tj**](ml-me:tj).");
        } else {
            assert_eq!(out, t, "{t:?}");
        }
    }
}

#[test]
fn channels_i_am_in_become_links_that_open_them() {
    assert_eq!(styled("see ~town-square"), "see [\\~town-square](https://chat.example.com/main/channels/town-square)");
    assert_eq!(styled("~dev_ops, then ~other"), "[\\~dev\\_ops](https://chat.example.com/main/channels/dev_ops), then ~other");
    assert_eq!(styled("~town-square~ struck"), "~town-square~ struck");
    assert_eq!(styled("~~town-square~~"), "~~town-square~~");
    let none = Known { server: String::new(), ..known() };
    assert_eq!(prepare("~town-square", &none), "~town-square");
}

#[test]
fn code_links_images_and_html_are_never_rewritten() {
    for t in [
        "`@bob` and `~town-square`",
        "``@bob``",
        "```\n@bob ~town-square\n```",
        "    @bob indented code",
        "[@bob](https://x.example)",
        "[say @bob here](https://x.example)",
        "<https://x.example/@bob>",
        "<span title=\"@bob\">x</span>",
        "[ref]: https://x.example/@bob",
        "[a][ref]\n\n[ref]: https://x.example/@bob",
        "![@bob](https://x.example/a.png)",
    ] {
        let out = styled(t);
        // images are turned into links by the image pass, which is the only change allowed
        let expect = if t.starts_with("![") { "[@bob](https://x.example/a.png)".to_string() } else { t.to_string() };
        assert_eq!(out, expect, "{t:?}");
    }
    // text around code is rewritten, the code is byte for byte what it was
    assert_eq!(styled("@bob `@bob` @bob"), "[@bob](ml-user:bob) `@bob` [@bob](ml-user:bob)");
}

#[test]
fn a_name_cannot_bring_an_image_back_or_nest_a_link() {
    for t in ["!@bob", "!!@bob", "!~town-square", "![x](@bob)", "[a](u)@bob", "!(@bob)", "![@bob][r]\n\n[r]: https://x.example/a.png", "[!@bob](https://x.example)"] {
        let out = styled(t);
        assert!(!has_image(&out), "image: {t:?} -> {out:?}");
        assert!(!has_nested_link(&out), "nested link: {t:?} -> {out:?}");
    }
}

fn has_nested_link(text: &str) -> bool {
    let mut depth = 0;
    for e in Parser::new_ext(text, opts()) {
        match e {
            Event::Start(Tag::Link { .. }) => {
                depth += 1;
                if depth > 1 {
                    return true;
                }
            }
            Event::End(TagEnd::Link) => depth -= 1,
            _ => {}
        }
    }
    false
}

/// Every outcome of `styled_names` is checked against the original on a grid of awkward pieces: the code in the output equals the code
/// in the input, no image and no nested link appears, and without any known name nothing changes.
#[test]
fn mixed_pieces_keep_code_and_never_make_images_or_nested_links() {
    let pieces = ["@bob", "~town-square", "`", "``", "```\n", "!", "[", "](https://x.example)", "](ml-user:bob)", "<", ">", "*", "_", "\\", " ", "\n", "[r]: u", "\n\n", "    ", "@tj", ":smile:", "~", "(", ")"];
    let mut n = 0u32;
    let mut seed = 7u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for _ in 0..4000 {
        let t: String = (0..(next() % 9 + 1)).map(|_| pieces[next() % pieces.len()]).collect();
        let code = |x: &str| -> Vec<String> { code_ranges(x).iter().map(|r| x[r.clone()].to_string()).collect() };
        let out = prepare(&t, &known());
        assert!(!has_image(&out), "image: {t:?} -> {out:?}");
        assert!(!has_nested_link(&out), "nested link: {t:?} -> {out:?}");
        // the code is the code it was without any name rewriting
        assert_eq!(code(&out), code(&prep(&t)), "code changed: {t:?} -> {out:?}");
        n += 1;
    }
    assert_eq!(n, 4000);
}

#[test]
fn links_that_show_another_address_are_found() {
    let d = |t: &str| disguised_links(&prep(t));
    assert_eq!(d("[google.com](https://evil.example/login)"), vec![("https://evil.example/login".to_string(), "google.com".to_string())]);
    assert_eq!(d("[https://www.bank.com/a](https://bank.evil.example)").len(), 1);
    assert_eq!(d("[ `paypal.com` ](https://evil.example)").len(), 1);
    assert_eq!(d("[example.org](https://example.org/page)"), vec![]); // same site
    assert_eq!(d("[www.example.org](https://example.org/x)"), vec![]); // www is the same site
    assert_eq!(d("[https://example.org](https://EXAMPLE.org:443/x)"), vec![]);
    assert_eq!(d("<https://example.org/x>"), vec![]);
    assert_eq!(d("[click here](https://evil.example)"), vec![]); // text that is not an address
    assert_eq!(d("[the docs for v1.2](https://x.example)"), vec![]);
    assert_eq!(d("[e.g.](https://x.example)"), vec![]);
    // file names are not addresses; real ones still are
    for f in ["main.rs", "README.md", "config.py", "index.js", "app.sh", "Cargo.toml", "run.pl", "notes.txt", "src/main.rs", "a.tar.gz"] {
        assert_eq!(d(&format!("[{f}](https://github.com/x/y/blob/main/{f})")), vec![], "{f}");
    }
    for t in ["github.com", "example.io", "www.example.xyz", "x.example/page", "https://a.b", "site.dev"] {
        assert_eq!(d(&format!("[{t}](https://evil.example)")).len(), 1, "{t}");
    }
    assert_eq!(d("[1.5](https://x.example)"), vec![]);
    assert_eq!(d("[mailto me](mailto:a@b.example)"), vec![]);
    assert_eq!(d("[good.com](https://good.com@evil.example/)").len(), 1); // login in the address: the host is evil.example
    assert_eq!(d("[trusted.com@evil.example](https://evil.example)"), vec![]); // text shows the real host (an email-looking text)
    assert_eq!(d("[10.0.0.1](https://evil.example)").len(), 1);
    assert_eq!(d("[ref][r]\n\n[r]: https://evil.example").len(), 0);
    assert_eq!(d("[bank.com][r]\n\n[r]: https://evil.example").len(), 1);
    // an invisible mark does not hide the address from the check
    for t in ["bank.com\u{200E}", "\u{200F}https://bank.com", "bank\u{200B}.com"] {
        assert_eq!(d(&format!("[{t}](https://evil.example)")).len(), 1, "{t:?}");
    }
    assert_eq!(d("[bank.com\u{200E}](https://bank.com)"), vec![]);
    // look-alike letters are asked about even when the link goes where it says
    for t in ["pаypal.com", "https://pаypal.com:443/x", "www.сосо.com"] {
        assert_eq!(d(&format!("[{t}](https://pаypal.com/x)")).len(), 1, "{t}");
    }
    assert_eq!(d("<https://pаypal.com/x>").len(), 1);
    assert!(imitates("сосо。com") && imitates("https://www．сосо．com/x"), "the other dots separate the parts too");
    assert_eq!(d("[https://почта.рф/a](https://почта.рф/a) [pаypal](https://x.example) [https://müller.de](https://müller.de)"), vec![]);
    // an image that was turned into a link is a link like any other
    assert_eq!(d("![bank.com](https://evil.example/x.png)").len(), 1);
}

#[test]
fn a_destination_with_percent_encoding_or_a_trailing_slash_is_still_matched() {
    // the watched key is the destination exactly as the parser reports it, which is what the renderer hands to the opener
    for dest in ["https://evil.example/a%20b/", "https://evil.example/p%C3%A4th?q=%2F#x", "https://evil.example", "https://evil.example/dir/"] {
        let found = disguised_links(&prep(&format!("[bank.com]({dest})")));
        assert_eq!(found.len(), 1, "{dest}");
        let ctx = eframe::egui::Context::default();
        let watched: std::collections::HashMap<String, String> = found.into_iter().collect();
        ctx.output_mut(|o| o.commands.push(eframe::egui::OutputCommand::OpenUrl(eframe::egui::OpenUrl::new_tab(dest))));
        assert!(take_disguised(&ctx, &watched, None).is_some(), "{dest}");
    }
}

#[test]
fn shown_text_with_a_login_or_a_second_word_is_still_checked() {
    let bad = |shown: &str, dest: &str| assert!(disguises(shown, dest), "{shown} -> {dest}");
    let ok = |shown: &str, dest: &str| assert!(!disguises(shown, dest), "{shown} -> {dest}");
    bad("https://paypal.com@evil.com", "https://evil.com"); // same host after the @, but the reader sees paypal.com first
    bad("https://paypal.com:x@evil.com/", "https://evil.com/");
    bad("https://user:pw@evil.com", "https://evil.com");
    bad("https://paypal.com%40evil.com", "https://evil.com"); // each spelling of the @
    bad("https://paypal.com＠evil.com", "https://evil.com");
    bad("https://paypal.com﹫evil.com/x", "https://evil.com");
    bad("hxxps://paypal.com/login", "https://evil.example/");
    bad("https://paypal.com /login", "https://evil.example/"); // whitespace inside the shown address
    ok("https://github.com/a@b", "https://github.com/a@b"); // an @ in the path is not a login
    bad("https://paypal.com now", "https://evil.example/"); // a second word does not hide the address
    bad("HTTPS://PayPal.COM./login", "https://evil.example/"); // capitals and a trailing dot
    bad("https://pаypal.com", "https://paypal.com"); // Cyrillic a: punycode differs from the destination
    bad("https://xn--pypal-4ve.com", "https://paypal.com");
    ok("HTTPS://PayPal.COM./login", "https://paypal.com/login"); // same site, however written
    ok("https://bücher.example", "https://xn--bcher-kva.example/");
    ok("https://www.paypal.com ", "https://paypal.com/");
    ok("john.doe@example.com", "https://example.com/contact"); // an e-mail address is not a login
    ok("see https://paypal.com for details", "https://evil.example/"); // a sentence, not an address
    assert_eq!(disguised_links(&prep("[https://paypal.com@evil.com](https://evil.com)")).len(), 1);
}

#[test]
fn intercepting_a_disguised_link_asks_once() {
    let ctx = eframe::egui::Context::default();
    let watched: std::collections::HashMap<String, String> = [("https://evil.example/".to_string(), "bank.com".to_string())].into();
    let open = |u: &str| ctx.output_mut(|o| o.commands.push(eframe::egui::OutputCommand::OpenUrl(eframe::egui::OpenUrl::new_tab(u))));
    open("https://fine.example/");
    open("https://evil.example/");
    assert_eq!(take_disguised(&ctx, &watched, None), Some(("bank.com".to_string(), "https://evil.example/".to_string())));
    assert_eq!(ctx.output(|o| o.commands.len()), 1); // the other link is still there for the filter
    open("https://evil.example/");
    assert_eq!(take_disguised(&ctx, &watched, Some("https://evil.example/")), None); // confirmed: passes
    assert_eq!(ctx.output(|o| o.commands.len()), 2);
    open("ml-user:bob");
    assert_eq!(take_mentions(&ctx), vec!["bob".to_string()]);
    open("ml-me:tj");
    assert_eq!(take_mentions(&ctx), vec!["tj".to_string()]);
}

/// Where the viewer paints the cells of a table, by its `:-:` row; also after a wide cell became narrow.
#[test]
fn table_columns_are_aligned() {
    let ctx = eframe::egui::Context::default();
    let mut md = egui_commonmark::CommonMarkCache::default();
    let mut draw = |text: &str| {
        let mut found = std::collections::HashMap::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                egui_commonmark::CommonMarkViewer::new().show(ui, &mut md, text);
            });
            out.textures_delta.clear();
            for s in &out.shapes {
                if let eframe::egui::Shape::Text(t) = &s.shape {
                    found.insert(t.galley.text().to_string(), t.visual_bounding_rect());
                }
            }
        }
        found
    };
    let near = |a: f32, b: f32| (a - b).abs() < 3.0;
    for wide in ["a very wide cell indeed", "less wide"] {
        let at = draw(&format!("|l{wide}|c{wide}|r{wide}|n{wide}|\n|:--|:-:|--:|---|\n|la|ca|ra|na|"));
        let (cell, head) = (|c: &str| at[&format!("{c}a")], |c: &str| at[&format!("{c}{wide}")]);
        assert!(near(cell("l").left(), head("l").left()) && near(cell("n").left(), head("n").left()), "{at:?}");
        assert!(near(cell("c").center().x, head("c").center().x), "{at:?}");
        assert!(near(cell("r").right(), head("r").right()), "{at:?}");
        assert!(head("n").left() - head("r").right() < 30.0, "a column stayed wide: {at:?}");
    }
}

#[test]
fn pieces_are_one_line_with_their_links() {
    let all = |t: &str| pieces(t).into_iter().map(|(t, d)| if d.is_empty() { t } else { format!("<{t}|{d}>") }).collect::<Vec<_>>().concat();
    assert_eq!(all("# Build  [**all** `ok`](https://a.example/)\n\n- one\n- [two](https://b.example/)[three](https://c.example/)"), "Build <all ok|https://a.example/> one <two|https://b.example/><three|https://c.example/> ");
    assert_eq!(all("[](https://a.example/) \n\n"), "");
}
