use std::hint::black_box;
use std::time::{Duration, Instant};

use kdoc_markdown::{ParseOptions, RenderOptions, parse_markdown, render_kdoc};

fn build_rich_markdown_section(idx: usize) -> String {
    format!(
        "## Section {idx}: Architecture & Performance\n\n\
This section covers **bold**, *italic*, ~~strike~~, `inline_code`, ==highlighted text==, and inline math $E = mc^2 + \\alpha_{{{idx}}}$.\n\
See also [specification](https://example.org/spec/{idx}) and local reference [details](./doc-{doc_ref:02}.md).\n\n\
> [!NOTE]\n\
> Informational callout for section {idx} with **important** notes and $a^2 + b^2 = c^2$.\n\n\
:::columns{{gap=20}}\n\
:::column{{width=50}}\n\
Left column content for section {idx}:\n\n\
- [x] Precompile regex patterns\n\
- [ ] Eliminate redundant clones\n\
:::\n\
:::column{{width=50}}\n\
Right column content for section {idx}:\n\n\
$$\n\
\\frac{{\\partial f_{idx}}}{{\\partial x}} = \\sum_{{i=1}}^{{n}} w_i x_i + b\n\
$$\n\
:::\n\
:::\n\n\
| Metric | Baseline | Target | Notes |\n\
| --- | ---: | ---: | --- |\n\
| Latency | {lat_base} ms | {lat_target} ms | ==improved== |\n\
| Memory | {mem_base} KB | {mem_target} KB | zero CGO |\n\n\
```go\n\
func processSection{idx}(items []int) int {{\n\
\ttotal := 0\n\
\tfor _, v := range items {{\n\
\t\ttotal += v * 2\n\
\t}}\n\
\treturn total\n\
}}\n\
```\n\n",
        doc_ref = (idx % 10) + 1,
        lat_base = 100 + idx,
        lat_target = 30 + idx,
        mem_base = 512 + idx * 8,
        mem_target = 128 + idx * 4,
    )
}

fn build_markdown_doc(sections: usize) -> Vec<u8> {
    let mut s = String::from(
        "---\ntitle: Benchmark Specification\nauthor: docfabric-bench\n---\n\n# Benchmark Specification\n\n",
    );
    for i in 1..=sections {
        s.push_str(&build_rich_markdown_section(i));
    }
    s.into_bytes()
}

fn bench<F: FnMut()>(name: &str, bytes: usize, mut f: F) {
    // Warm up
    for _ in 0..5 {
        f();
    }
    let min_time = Duration::from_millis(800);
    let mut iters = 0u64;
    let start = Instant::now();
    while start.elapsed() < min_time || iters < 20 {
        f();
        iters += 1;
    }
    let elapsed = start.elapsed();
    let per_op_us = elapsed.as_secs_f64() * 1_000_000.0 / (iters as f64);
    let mb_per_s = (bytes as f64 * iters as f64) / (1024.0 * 1024.0) / elapsed.as_secs_f64();
    println!("{name:<28} {iters:>8} iters  {per_op_us:>9.2} µs/op  {mb_per_s:>8.2} MB/s  ({bytes} B)");
}

fn main() {
    let small = build_markdown_doc(1);
    let large = build_markdown_doc(40);
    let opts = ParseOptions {
        file_name: "spec.md".to_string(),
        entry_path: "docs/spec.md".to_string(),
        ..Default::default()
    };

    let parsed_small = parse_markdown(&small, &opts).expect("small parse must succeed");
    let parsed_large = parse_markdown(&large, &opts).expect("large parse must succeed");
    let render_opts = RenderOptions::default();

    bench("Parse/Small (1 sec)", small.len(), || {
        black_box(parse_markdown(black_box(&small), &opts).unwrap());
    });
    bench("Parse/Large (40 sec)", large.len(), || {
        black_box(parse_markdown(black_box(&large), &opts).unwrap());
    });
    bench("RenderKDoc/Small (1 sec)", small.len(), || {
        black_box(render_kdoc(black_box(&parsed_small.document), &render_opts).unwrap());
    });
    bench("RenderKDoc/Large (40 sec)", large.len(), || {
        black_box(render_kdoc(black_box(&parsed_large.document), &render_opts).unwrap());
    });
}
