# Release notes

A page with a bit of everything, to see how it reads and how it feels to edit.

![Downloads by month](images/chart.svg)

## What changed

- [x] Tables, pictures and diagrams show while editing
- [x] Checkboxes can be ticked, and [links](tables.md) followed
- [ ] Changes show on the page itself
  - Nested, with `code`

| Area    | Before | After |
| ------- | -----: | ----: |
| Opening | 310 ms | 45 ms |
| Typing  |  38 ms | 19 ms |

> The numbers in this table are made up.

## How it works

```mermaid
flowchart LR
    Source --> Parser --> Page
    Page -->|click| Source
```

```rust
fn main() {
    println!("Copy me");
}
```

---

That is all.
