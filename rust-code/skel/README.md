# skel

A small typed language for writing down the skeleton of a piece of code: its states, its
branches, its failure handling and the order in which it talks to other systems. A spec does
not run. It is type-checked, so that the cases a reader has to think about are the cases the
types force the author to write.

A spec can stop at one service, or go end to end: a client, the services behind it and their
stores each get their own component, and a call from one to the next is checked against the
callee's spec.

It exists for reviewing large amounts of code. A spec is a few times shorter than the code it
describes, a person can read all of it, and a model can compare it with the code or write the
code from it.

- Example: [`examples/orders.skel`](examples/orders.skel) is a service, and
  [`examples/app.skel`](examples/app.skel) is the client that calls it.
- Example: [`examples/player.skel`](examples/player.skel) is a long-running process: state it
  keeps, one instance per device, timers, and calls that are not waited for.

## Use

```sh
bazel run //rust-code/skel -- check $PWD/path/to/spec.skel     # type-check, exit 1 on any error
bazel run //rust-code/skel -- seq $PWD/path/to/app.skel App.tapPay   # Mermaid sequence diagram
bazel run //rust-code/skel -- seq --json $PWD/path/to/app.skel App.tapPay   # the same flow as a tree
bazel run //rust-code/skel -- seq --html $PWD/path/to/app.skel > app.html   # a page that draws every entry fn
bazel run //rust-code/skel -- diff $PWD/old/app.skel $PWD/app.skel          # what changed, and which flows it reaches
bazel run //rust-code/skel -- diff --html $PWD/old/app.skel $PWD/app.skel > diff.html   # the same as a page
```

To check a spec in CI, add a test next to it:

```starlark
load("//rust-code/skel:defs.bzl", "skel_test")

skel_test(
    name = "spec_test",
    srcs = ["app.skel"],
    data = ["shared-types.skel"],          # files that are only imported
)
```

## Editor support

`skel lsp` is a language server (LSP over stdin and stdout), and `tree-sitter-skel/` is a
tree-sitter grammar for highlighting and folding.

The language server uses the same parser and checker as `skel check`, on the text in the editor:

- Diagnostics as you type: syntax, types and `@` references. An error inside an imported file
  is shown on the `import` line.
- Hover: the declaration and the comment above it, or the type of a local name.
- Go to definition, also from an `import` to its file and from a `@ "path#text"` to that text
  in the code.
- Find references and rename, across the open files and the `.skel` files in the same directory.
- Outline of types, errors, components and fns.
- Completion of keywords and declared names, of a component's fns after `Bank.`, and of a
  record's fields after `order.`.

It takes `--no-refs` and `--repo NAME=DIR` like `skel check`. The parser stops at the first
syntax error, so while a file does not parse it shows that one error and only completion works.

### Neovim

`nvim/` is a runtime directory: the file type, the server's config, the queries and the parser.

```sh
./rust-code/link.sh     # puts skel in ~/bin and the parser in rust-code/skel/nvim/parser
```

```lua
vim.opt.runtimepath:append(vim.fn.expand('~/ws/bazel-demo/rust-code/skel/nvim'))
vim.lsp.enable('skel')
```

### Changing the grammar

`tree-sitter-skel/grammar.js` follows `src/parse.rs`, and `src/scanner.c` holds the one rule
that needs the line break: the value of `return` starts on the same line. After editing either:

```sh
cd rust-code/skel/tree-sitter-skel
tree-sitter generate                               # rewrites src/parser.c, which is checked in
tree-sitter parse ../examples/orders.skel          # prints the tree, with ERROR where it fails
bazel build //rust-code/skel/tree-sitter-skel:skel.so
```

## The language in one example

```
type OrderId                                  // opaque: cannot be mixed up with another id
type ChargeId
type State = Draft | Paid | Shipped | Cancelled
  transitions { Draft -> Paid | Cancelled, Paid -> Shipped | Cancelled }
type Order { id: OrderId, state: State, charge: ChargeId? }
type Screen = Receipt(state: State) | CardDeclined | TryAgain

error NotFound, Declined, Unavailable

store Db {                                    // a system with transactions
  fn order(id: OrderId) -> Order?
  fn put(order: Order)
}
actor Bank {                                  // a system described only by its calls
  fn charge(id: OrderId) -> ChargeId ! Declined, Unavailable
}

service Orders {
  @ "../orders/pay.go#func Pay"               // where the code lives
  entry fn pay(id: OrderId) -> State ! NotFound, Declined, Unavailable {
    let charge = Bank.charge(id)?             // `?` passes the error on to the caller
    atomic Db {
      let Some(order) = Db.order(id) else { fail NotFound }
      match order.state {
        Draft => order.state = Paid
        Paid | Shipped | Cancelled => return order.state
      }
      order.charge = charge
      Db.put(order)
    }
    return order.state
  }
}

client App {
  entry fn tapPay(id: OrderId) -> Screen {
    let state = Orders.pay(id) catch {        // the client must answer every error
      Declined => return CardDeclined
      NotFound | Unavailable => return TryAgain
    }
    return Receipt(state)
  }
}
```

`skel seq spec.skel App.tapPay` draws that as one diagram with a lane for `App`, `Orders`,
`Bank` and `Db`.

## A process that keeps state

A component can hold state, exist once per key, do things on a clock, and start work it does
not wait for:

```
service Music per speaker: SpeakerId {        // one Music per speaker; `speaker` is in scope
  var queue: [Song]                           // in memory: a restart loses it
  var current: Int?
  saved level: Int                            // kept across restarts

  entry fn play(songs: [Song]) -> Bool {
    queue = queue + songs
    for song in songs {
      spawn fetch(song) catch { NoFile => note "logged: {song.title} is skipped later" }
    }
    if let Some(at) = current { return at > 0 }
    current = 0
    say("Playing at {level} percent.")
    return true
  }

  entry fn keep_alive() every 20s {
    Board.ping() catch { Offline => lost() }
  }

  entry fn stay_connected() {
    loop {
      Board.connect() catch { Offline => note "logged" }
      wait 1s
    }
  }

  fn say(sentence: Str) = Board.play(spoken(sentence))
}

client Phone {
  entry fn press(speaker: SpeakerId, songs: [Song]) -> Bool = Music[speaker].play(songs)
}
```

- Reading the declarations answers what a restart loses (`var`) and what it keeps (`saved`).
- `Board.ping()` inside `Music` reaches the board of the same speaker, because both are
  `per` a `SpeakerId`. A caller that is not per speaker names one: `Music[speaker].play(...)`.
- A diagram shows every change to a component's state, draws `spawn` as a call with no answer,
  `loop` as a frame marked "forever", and says how often an `every` entry runs.

`skel seq --html spec.skel` prints one self-contained page, with no network access needed to open
it. The page lists every `entry fn` of the file (or the fns you name after the file), shows the
spec, and draws the chosen flow:

- One lane per component, coloured by kind. A bar on a lane means it is running a call.
- A branch (`if`, `match`, `catch`, `for`, `atomic`) is a frame, with its condition written on the
  lane that decides it.
- A `return` or `fail` inside a called component is the dashed arrow back to the caller.
- A flow opens folded to fit the window: every call starts closed, then calls are opened level
  by level, smallest first, until the next one would no longer fit. A closed call's answer lists
  the errors it can fail with. "Fold all" and "Unfold all" close or open every call.
- The page opens on a map of the components: clients on the left, then the services in the
  order calls reach them. A system or store that only one component calls is listed inside
  that component instead of being a box of its own, so the arrows show how the services
  work together. Pointing at a box lights up its arrows and neighbours and dims the rest.
- Clicking a box puts that component in the middle: what it remembers and its operations in
  a card, the components that call it on the left, the ones it calls on the right, and an
  arrow between each operation and each neighbour it involves. Clicking a neighbour moves
  on to it, "flow ›" opens an operation's diagram, and Esc goes back to the whole map. The
  box at the top of a lane in a flow, and a component's heading in the list, lead here too.
- Clicking a step highlights its line in the spec.
- In the spec, pointing at a name shows its declaration and the comment above it, and clicking
  the name goes there. "Back" returns to where you were.
- Pointing at a keyword says what the concept is, and clicking it opens "Concepts" at that
  entry. The drawer starts with one small spec that answers the four questions a spec is for
  (who, what happens, what is remembered, what can go wrong), then lists each part of the
  language under its question as one line that opens into an explanation, a generic example,
  what the checker guarantees, and how it is drawn. The button is also at the top of the list.
- The line between the spec and the diagram can be dragged; a double-click resets it.
- The comment above a flow's `fn` is shown when the flow is opened, and cut to one line in the
  list. "Legend and keys" under the list explains the shapes and the keyboard.
- To paste a flow into a document that draws Mermaid, use `skel seq spec.skel Component.fn`.
- For screenshots and for scripts that wrap the page: `?shot` lays it out without scroll areas,
  `?nospec` hides the spec, `?open=all` or `?open=none` picks what is open, `#Component.fn` picks
  the flow. The page sets `window.RENDERED` and `window.PLAN` (the drawn size) after each draw and
  fires a `skel:flow` event on `document` when the flow changes.

## Comparing two versions

`skel diff BEFORE AFTER` says what a change to a spec means. `BEFORE` is the older root file, or a
directory that holds it under the same name. It compares what the two specs declare, not their
text, so layout, the order of declarations and a move to another file are not changes.

```
2 behaviour changes, 1 data change.
Reaches 2 of 9 flows: Orders.pay, and through it App.tapPay.

BEHAVIOUR: what happens

  Orders.pay                                                        orders.skel:41
    `Bank.charge(order)?` now depends on `if order.total > 0`
      + if order.total > 0
          Bank.charge(order)?    <- as before
    reaches Orders.pay, and through it App.tapPay
```

- Every change is reported once, where it was made, however many flows draw it. Under it are the
  flows it reaches: first the entries that run the changed lines themselves, then the entries
  that get there by calling one of those.
- The changes come in five groups. Behaviour is what happens: steps, signatures, state, timers,
  guards. Data is types, errors and constants, with the fns that use them. Descriptions are the
  comments on things that have no body (a fact, another system, a state field, an id), where the
  comment is all the spec says. Restructured is the same thing under another name or in another
  place. Documentation is the other comments and the `@` references.
- A changed body is shown as the lines that differ, under the branches that lead to them. `+` is
  new, `-` is gone, and a line with neither is there to say where you are.
- A step that was put inside a new `if`, `match` or loop is shown once, as before, under the new
  condition, and the sentence above the lines says so. Taking a condition away reads the same
  way round.
- A fn, component, type, constant or parameter that is the same but for its name is a rename:
  one line, and none for the places that use it. A fn that gains or loses a parameter is one
  change that counts the calls updated to match and says what they pass for a new parameter. A
  call that passes something else, or changed in any other way, is listed on its own.
- Steps that moved into a new fn, or back out of a removed one, are one line that names the fn.
  A new or removed fn is listed with its whole body.
- Arms of a `match` or `catch` are matched by their pattern, so reordering them is no change,
  unless two of them can fit the same value: then which one is tried first is reported.
- What it does not report: a comment that is not attached to a declaration, and a difference
  that the language itself ignores. A flow is "untouched" when it runs no changed line and uses
  no changed type, constant or state field; it can still see state that a changed flow writes
  differently.
- When either file does not parse, it prints the parser's error and the lines of text that
  differ. When either fails `skel check`, it compares them anyway and warns.

`skel diff --html` prints a page that holds nothing but the comparison. It has two halves:

- On the left, the changes. Each changed thing is a card with two columns, "Before" and "Now",
  lined up row by row: a row that is only on the left is gone, a row that is only on the right is
  new, and a row on both sides differs where it is tinted. Rows with no tint are there to say
  where you are. Cards are grouped by the flows they affect, biggest change first. Renames and
  moves are one line each under the cards, and comments and `@` references are a closed list at
  the end.
- On the right, one affected flow, drawn as the newer spec has it and folded down to the change:
  the calls and branches that lead to it are open, and everything else is a line that says how
  many steps or cases it stands for, with "+ show". A new step is a green row marked `+`, a
  changed or moved step is marked `~`, and a step that is gone is a struck-through red row marked
  `−`, where it used to run. When the same fn is drawn many times, the first one is opened and
  the others say "change inside".
- Clicking a card shows its change in the flow, and clicking a marked step lights up its card.
  The names at the top switch between the affected flows, `n` and `p` step through the changes,
  and "Show the whole flow" unfolds the flow as the normal page would.

`skel seq --json` prints the same flow as a tree, for a renderer of your own: the lanes with their
kind, and the steps in order. A step is a `call` (with the callee's steps nested under `reply`), a
`helper` (a fn of the same component, inlined), a `group` (`if`, `else`, `match`, `catch`, `for` or
`atomic`, with one list of steps per branch), an `exit` (`return` or `fail`, with `to` naming the
lane it answers) or a `note`. Every step carries the `file` and `line` of the spec it comes from.
A `call` or `helper` started with `spawn` has `detached` set.

## Declarations

| Form | Meaning |
|---|---|
| `type Name` | Opaque type. Use one per kind of id or token. |
| `type Name { field: T, ... }` | Record. Commas between fields are optional. |
| `type Name = A \| B(x: T) \| C` | Sum type. A variant can carry fields. |
| `... transitions { A -> B \| C, ... }` | The only assignments allowed to a field of that sum type. |
| `error A, B` | Error names. |
| `import "other.skel"` | Use the declarations of another file, relative to this one. |
| `actor Name { fn ... }` | A component outside the spec: another system, known only by what can be called on it. Its fns have no body and it holds no state, so no flow starts there and nothing about its insides is claimed. |
| `store Name { fn ... }` | The same, for a database: the one kind that supports `atomic`. |
| `service Name { fn ... }`, `client Name { fn ... }` | Components the spec describes: they can have fns with bodies, entries and state. A service is what you run; a client is where a flow starts. |
| the same component again | Declaring a component a second time, in the same file or an imported one, adds functions to it. A large service can be split by topic. |
| `service Name per key: T { ... }` | One instance of the component for each `T`, for any kind of component. `key` is a read-only name in its functions. |
| `service Name guard check { ... }` | `check` is a fn of the component. Every `entry` fn with a body runs it first, takes its parameters before its own, and can fail with its errors. `open entry fn` is exempt. The reader sees at the top who may call the component, and no entry can forget the check: it also covers entries the component gains in another block or file. |
| `var name: T`, `saved name: T` | Inside a component: state it holds, read and assigned by its functions like a variable. `var` is in memory and lost on a restart; `saved` survives one. With `per`, each instance has its own. |
| `const name = 15s` | A named value. |
| `fn name(p: T) -> R ! A, B` | Without a body: a fact or helper the spec takes as given. With a body: logic. |
| `entry fn ...` | Its component's public surface: an RPC, a screen action, a timer, a consumer. |
| `entry fn tick() every 20s { ... }` | An entry that runs on a clock. |
| `fn name(p: T) -> R = e` | A body that is one expression: the result, or for a fn without a result one call. |
| `@ "path#text"` | Before a `type`, a component or a `fn`: the file, relative to the spec, that implements it, and a string that file must contain. It can also end the line of a component header, a `fn` signature or a `var`: `entry fn pay(id: OrderId) @ "pay.go#func Pay" {`. |
| `@ "#text"` | Inside a component whose header has an `@ "path"`: that file must contain the text. `service Orders @ "../orders/pay.go" { entry fn pay() @ "#func Pay" { ... } }` |
| `@ "repo:path#text"` | The same for code in another repository. Checked when `skel check --repo repo=DIR` says where that repository is checked out, skipped otherwise. A declaration can carry several `@` lines, one per implementation. |

Types: `Bool`, `Int`, `Str`, `Time`, `Duration`, `T?` (optional), `[T]` (list), `{K: V}` (map),
`(A, B)` (tuple), and declared names. Literals: `42`, `"text"`, `true`, `750ms`, `15s`, `1m`,
`24h`, `14d`. Names of types, variants, components and errors start with a capital; values do not.

A `fn` lives at the top level or inside a component. Inside a component, a plain call
`helper(x)` finds the component's own functions first, then the top-level ones;
`Other.call(x)` crosses to another component and may only name an `entry` function when that
function has a body. A component that is `per` a key is called as `Other[key].call(x)`; the
`[key]` is left out between two components that are per the same type, where it means "mine".

A `fn` parameter is read-only unless it is `mut`. `where p.field in A | B` after the signature
states which variants the caller must have narrowed the field to.

## Statements

| Form | Meaning |
|---|---|
| `let x = e` | Bind. `let x: T = e` annotates. |
| `let Some(x) = e else { ... }` | Bind when the pattern matches; the else block must return or fail. |
| `x.field = e`, `x = e` | Assign. |
| `map[key] = e`, `map[key] = None` | Put an entry in a map, or take it out. `list[i] = e` replaces an element. |
| `if c { } else { }` | |
| `if let Some(x) = e { } else { }` | Runs the first block when the pattern matches, with its names bound there. |
| `match e { A => ..., B(x) \| C => { ... } }` | Must cover every case. `match (a, b) { ... }` is a decision table. |
| `for x in list { }`, `for (k, v) in map { }` | |
| `atomic Db { ... }` | One transaction. `fail` inside it rolls back; `return` commits. Names bound inside stay visible after it. |
| `return e`, `fail NotFound "detail"` | |
| `e` as the last line | In a fn with a result, an expression that ends the body is the result. So is one that ends a `match` arm, an `if`/`else` branch or an `atomic` block that itself ends the body: `Paid => { notify(); true }`. |
| `note "text"` | Something the code does that the types do not capture. |
| `loop { ... }` | Runs until a `return` or `fail` inside it: a reconnect loop, a worker. |
| `wait 5s` | Nothing happens for that long. |
| `spawn Actor.call(x)`, `spawn helper(x)` | Starts the call and does not wait: there is no result, and what follows does not depend on it. Its errors are handled on the spot with `catch`. |
| `Actor.call(x)`, `helper(x)` | A call on its own line. |

Expressions: `==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `&&`, `||`, `!`, `x.field`, `map[key]`
(optional result), `list[i]`, `Variant(e)`, `Some(e)`, `None`, `Record{field: e, other}`,
`[a, b]`, `(a, b)`. `Time - Time` is a `Duration`; `Time + Duration` is a `Time`; `list + list`
joins two lists.

`[x in list where x.id != id]` is the entries of a list that pass a test, and
`[(key, value) in map where value.admin]` the same for a map, as pairs. `count(c)` is the number
of entries of a list or map, `any(c)` whether it has one, and `first(c)` the first one, if any:
`any([p in pairings where p.admin])`.

A string can name values with `{name}` or `{name.field}`: `"Timer set for {length}."`. The names
are checked like any other use, also in the text of a `note` and of a `fail`, and nothing else
in braces is special.

A call that can fail must say what happens, right at the call:

```
let user = Users.get(id)?                                    // pass every error on
Chat.close(id) catch { Unavailable => note "retried later" } // handle each one
let page = Web.get(url) catch { Timeout => return, _ => fail Unavailable }
```

Patterns: `_`, a lower-case name (binds), `Variant`, `Variant(p, ...)`, `Some(p)`, `None`,
`(p, q)`, `true`, `false`. `Variant` without parentheses matches any fields.

The value of `return` and the detail of `fail` start on the same line as the keyword, and a
call or index bracket touches the name before it. Otherwise newlines do not matter and `;` is
optional.

## What the checker rejects

- A type error: wrong argument, unknown field, `UserId` passed where `OrderId` is expected,
  an optional used without unwrapping.
- A `match` that misses a case (it names one), or has an arm no value can reach.
- A `let` pattern that can fail and has no `else`.
- A call that can fail with neither `?` nor `catch`; a `?` whose errors the enclosing `fn`
  does not declare; a `catch` that leaves an error out; `fail` with an undeclared error.
- A state change `transitions` does not list. The checker tracks which variants a field can
  hold after `match`, `if x.state == A`, an early return and an assignment, so
  `order.state = Paid` is accepted only where the order is known to be `Draft`.
- A call whose `where` clause the caller has not established.
- A call from one component to a function of another that has a body and is not `entry`.
- A call to a `per` component that does not say which instance, from a component that is not
  per the same type.
- A `guard` that is not a fn of the component, and a `#text` reference in a component whose
  header names no file.
- `open` on a fn that is not an `entry`, or in a component that has no `guard`.
- State or a fn with a body in an `actor` or a `store`.
- `every` on anything but an `entry` with a body: a timer starts a flow from outside.
- A `fn` with a body that lists after `!` an error it can never fail with, or marks `mut` a
  parameter it never changes. A signature says exactly what can happen, not what might.
- `spawn` on a call that passes its errors on with `?`.
- Inside `atomic Db`, a call that reaches any component other than `Db`, directly or through
  another `fn`. Effects on other systems go before or after the transaction.
- An `atomic` block inside another, directly or through another `fn`.
- Assigning through a parameter that is not `mut`, assigning to a `const`, or replacing a
  whole record that has a field with `transitions`, its own or a nested record's (assign the
  fields, or bind a new name).
- Assigning an optional, list, map, tuple or sum variant that holds a type with `transitions`.
  A state that changes must be a plain field, so that every change goes through `transitions`.
- Alternatives of one `match` arm that bind different names or types.
- A `fn` that can end without returning its result; code after `return` or `fail`.
- A `@` reference whose file is missing or does not contain the text (`--no-refs` skips
  this, and `skel_test` passes it because the referenced files are not test inputs).

It warns about a `fn` that nothing calls and that is not `entry`, and about a `type`, an
`error` or a `const` that nothing uses. Both look only at the file being checked, so check the
file that imports the others.

## Writing a spec

- For an end-to-end spec, give each client and each service its own file and component,
  and `import` the callee from the caller. Start a diagram from the client's `entry`.
- A hop that only passes things along (a gateway, a queue, a proxy) is optional. Leave it
  out and call the next component directly, or declare it as an `actor` when what it does
  matters, for example when it can drop or delay the message.
- Give every id its own opaque type, and make every "may be absent" a `?`. Most of the edge
  cases come from these two.
- Put each decision in a `match` on a sum type, or on a tuple when several facts decide
  together. Prefer a sum type to a pair of booleans.
- Declare an error on a call only when callers treat it differently. A failure that is
  handled the same way everywhere belongs in one comment at the top of the file.
- Keep the order of calls to other components as it is in the code. The order is the sequence diagram.
- Declare a bodyless `fn` for a predicate or a calculation whose details do not change the
  structure, with one comment that says what it means.
- Use `note` for behaviour worth knowing that has no branch: a counter that is the only
  trace of a dropped failure, a field written on the side.
- Give a component its state as `var` and `saved` fields instead of a `store` when the state
  is the component's own memory or file. Keep `store` for a database or another system, and
  for anything that needs `atomic`.
- Make a component `per` the thing it exists once for (a device, a connection, a tenant)
  instead of passing that id to every function.
- Write a timer as `every`, a retry as `loop` with `wait`, and work handed to a queue or a
  background task as `spawn`. The reader then sees what the caller waits for.
- When every public call of a component needs the same check (a signature, a session, a role),
  make it the component's `guard`, and mark the few calls that skip it `open`.
- Give the component its file once, on its header, and point each fn at its code with
  `@ "#text"` at the end of the signature line.
- Leave out logging, metrics, retries inside clients and field-by-field copying.

## Limits

- Every imported file is loaded whole; there is no selective import and no namespace, so
  type and component names are global.
- A call is synchronous unless it is spawned. A queue between two components, and what
  happens when it is full, is a comment.
- A name narrowed to some variants is forgotten for a component's own state after any call
  to a fn with a body, since that fn may change it.
- No generics, closures or arithmetic beyond `+` and `-`.
- A `fn` with a `mut` parameter drops what the caller knew about that argument's variants.
- The reference check is textual. Nothing verifies that the code behaves like the spec; that
  comparison is for a reviewer or a model.
