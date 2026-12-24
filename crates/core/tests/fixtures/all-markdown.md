# Every construct

A paragraph with **bold**, *italic*, ~~strike~~ and `code`, plus ***bold
italic*** and **bold with *italic* inside** and a [link with **bold**
and `code`](https://example.com/a_b) in it.

This paragraph is hard-wrapped
across three lines in the source
and keeps its three lines.

A hard break ends this line  
and this one starts the next.

Obsidian: [[slug]], [[note#^block]], [[note|alias]], ![[embed]],
![[name.png|300]] and ==highlight==, and [[snake_case_note]] too.

Code with stars: `a **b** c`, with a backtick: ``a ` b``, and
`![[embedded.png]]` stays code.

Escapes: \*not italic\*, 1\. not a list, \# not a heading, \[not a
link\], and entities &amp; &copy; &#35;.

Images stay as written: ![a cat](cat.png) and <b>html</b> too.

![a dog](dog.png)

![[Photo 1.JPG|300]]

![[Some note]]

Chinese 中文段落，带有**粗体**。 Emoji 🎉 and 👩‍💻 work.

---

- top bullet
  - second-level bullet
    1. third-level number
    2. another number
  - [ ] a todo under the bullet
  - [x] a done todo
    that wraps onto a second line
1. numbered top
   - bullet under a number
     - [ ] todo at level three

> First quote line
> second quote line
> third quote line

> [!note]
> A callout stays a quote.

***

```rust
fn main() {
    let s = "**not bold**";
}
```

    indented code
    keeps its lines

| Name | **Bold** head |
| :--- | ---: |
| *it* | `code` |
| [l](https://x.y) | ~~gone~~ |

___

The end.
