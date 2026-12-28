A plugin is a page of its own over the person's lists: a form that writes in several lists, a counter, a desk. Offer one when the person asks for a screen, a form or a button; to only keep records, a list with fields (sections.offer) is enough. You write `tables` and `code`. ARK draws the page with its own look.

# Tables
What it reads and writes. The person picks which of their lists each one is, and what is missing is made for it.
- `role`, and each field's `name`: short words the code uses. `title` and `label`: what the person reads, in their language. `lists` is what they have: when one fits, copy its title and its field names letter by letter, and do not ask for another.
- `access`: "read" or "write". Ask for "write" only where the code writes.
- The first field is text and names the row. Kinds: text, number, money, date, choice (`options`: [{ "name", "label" }]), link (`role` of another table).
- `"fixed": true` on a field it only reads in a table it writes.

# Code
Plain JavaScript in a worker. It has `ark.send`, `ark.on` and the language. No page, network, files, storage, imports or HTML.
It hears: `{ start: { shapes, kept } }`, `{ changed: true }` (rows are others now: read again), `{ event }`, `{ answer: n, value }` or `{ answer: n, refused: { code } }`.
It says: `{ screen: { body: [...] } }` (the whole screen, each time), `{ ask: n, op, input }`, `{ keep: value }` (given back in `start.kept`).

Values are typed: { "text": "Ana" }, { "number": "1.5" } (a string), { "money": 1250 } (whole cents), { "date": "2027-01-31" }, { "choice": "<name>" }, { "link": "<row id>" }. So `is` and `equals` never take a bare string or number: `{ is: { text: "Ana" } }`. No value is null or not there. Add amounts as whole cents, never as decimals. The currency of a money field is in `shapes` (one for each table: `id` is the role, `fields` with `id`, `currency`).

Reading: op "rows", { role, search, equals: { field: value }, sort: { field, down }, after: "<row id>" }. Answers at most 200: { rows: [{ id, rev, values }], count, more, names: { "<linked row id>": "its name" } }.
Writing: op "write", { key, ops }. All or nothing. The same `key` writes once.
- { op: "add", role, name, values: { field: { is: value } } }. Every add fills the first field of its table in `values`, never empty: `name` is not the row's name, only a word for links in the same write. What an event gives as `value` has its kind already, so write it as `{ is: value }`, not `{ is: { text: value } }`. "next" for a number field gives the highest plus one. { "added": "<name>" } links to a row added before in the same write.
- { op: "set", row, rev, values: { field: { is: value } } }. null empties a field.
- { op: "increase", row, field, by: "-1" } for stock and counters.
Nothing is deleted. At most 100 ops a write, 20 writes and 60 reads in 10 s (code "too_fast": wait and ask again).

# Screen
Each part has `is` and a `key` that stays the same.
- column, row: `of` (a row has at most 4). `side: true` on a column of a row makes it narrow.
- text: `text`, `as` "title", "plain" or "quiet".
- field: `label`, `kind`, `currency` for money, `value`, `wrong` (why it cannot be), `focus`, `empties` (after Enter).
- choice: `label`, `options` [{ id, label }] at most 50, `value` an id.
- button: `text`, `main` (one a screen), `off`. `open: "<role>"` shows that list. `print: { name, body }` prints, with column, row, text, list and total.
- list: `columns` [{ key, label, kind, currency, edit }] at most 8, `rows` [{ id, values: { column: value }, wrong }], `empty`, `press: true` when a row can be chosen (without it a press on a row says nothing), `remove: true`.
- chart: `label`, `as` "columns", "bars" (names that are not dates) or "line", `kind` number or money, `currency`, `points` [{ id, label }], `series` [{ label, values: [one value or null for each point] }] at most 4, `press` (`row` is the point's id). At most 60 points, a line 400.
- total: `label`, `kind`, `currency`, `value`.
Text of a label, option or button: at most 80 characters. A field, column or total is text, number, money or date.
Events: { on: "press" | "change" | "enter" | "typing" | "remove", key, value, row, column }. A field says "typing" at each pause and "change" when it is left: keep the value on both, write on neither. `value` is typed as above or null, never a bare string: what was typed is `value?.text ?? ""` in a text field and `Number(value?.number)` in a number field, and a choice gives `value?.choice`, the option's id. A field takes the same typed value back in its `value`.

# Well made
- One main button. It is off until it can work. Say why beside the field that is wrong.
- When a list it needs is empty, a button with `open` to add to it.
- After a write that is refused, keep what was typed.
- The page already shows the plugin's name: no title that repeats it.
- No explaining text: labels are enough. In the person's language.

# A whole one
