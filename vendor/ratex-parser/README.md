# ratex-parser 0.1.16, changed

The LaTeX parser of [RaTeX](https://github.com/erweixin/RaTeX) (MIT, `LICENSE`), from crates.io, vendored because message text is hostile
input and some of upstream's limits are missing or too high for a chat app. `latex-helper` is its only user: a process of its own, which its hard limits end when a formula gets past the ones here (docs/decisions.md). Each change is marked
`matterless:` in the source:

| File | Change | Why |
|---|---|---|
| `src/environments.rs` | `alignat` takes at most 100 column pairs, and makes no more columns than a row uses | the count drove a loop: 39 bytes took 26 GB; empty arrays of 200 columns took 134 MB |
| `src/stack_safety.rs` | the column specs of an array count as nodes | the layout copies them at every level |
| `src/parser.rs` | an unbraced size is at most 64 bytes | the text was matched again for every token: 1 KB took more than 10 s |
| `src/parser.rs` | at most 4 combining accents on one letter | each is a node that no other limit counts: 2.6 KB took 151 MB |
| `src/parser.rs`, `src/macro_expander.rs` | ligatures, Unicode scripts and macro arguments no longer insert or remove inside a list | quadratic time |
| `src/expansion_budget.rs` | 10,000 tokens and 512 KB from macros (was 100,000 and 8 MB) | memory |
| `src/stack_safety.rs` | layout work at most 24,000 (was 65,536; 8,000 here before the parser had a process of its own, which refused a 12x12 matrix with a wide accent in each cell: mtl-yavp); braces, long arrows and wide accents count 32; what is inside a `CD` arrow counts double | up to 1.3 GB of layout; nested `CD` doubled its time at each level |
| `src/stack_safety.rs` | if there is a `\middle` anywhere, what is inside a `\left...\right` counts double; web addresses and the text of `\htmlStyle` count 1 for each 32 bytes | the layout does such a body twice, and writes all of it out as the key of a cache: up to 526 ms |
| `src/lib.rs` and where the limits are | `NO_LIMITS` switches the limits of this table off, in debug builds only | the tests of what holds the process without them (`latex-helper/tests/limits.rs`) |
| `src/stack_safety.rs` | every node counts once more for each 4 levels around it | the layout copies what is inside at each level: up to 61 MB |

`// secret-ok` marks variables called `token` that `tools/check-secrets.sh` would take for a secret.

Left out: the `mhchem` extension (its feature must stay off), the command line program, the test files. To update: copy the new `src/`, apply
the marked changes again, run upstream's tests, then the tests of `latex-helper`. With these limits six of upstream's tests fail
(four in `layout_resource_tests`, `unicode_accent_depth_is_bounded_in_math_and_text` and `bounded_expansion_allocations`): they check the old
numbers. With the old numbers put back, and no limit on accents, all pass.
