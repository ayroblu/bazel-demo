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

## Use

```sh
bazel run //rust-code/skel -- check $PWD/path/to/spec.skel     # type-check, exit 1 on any error
bazel run //rust-code/skel -- seq $PWD/path/to/app.skel App.tapPay   # Mermaid sequence diagram
bazel run //rust-code/skel -- seq --json $PWD/path/to/app.skel App.tapPay   # the same flow as a tree
bazel run //rust-code/skel -- seq --html $PWD/path/to/app.skel > app.html   # a page that draws every entry fn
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

`skel seq --html spec.skel` prints one self-contained page, with no network access needed to open
it. The page lists every `entry fn` of the file (or the fns you name after the file), shows the
spec, and draws the chosen flow:

- One lane per component, coloured by kind. A bar on a lane means it is running a call.
- A branch (`if`, `match`, `catch`, `for`, `atomic`) is a frame, with its condition written on the
  lane that decides it.
- A `return` or `fail` inside a called component is the dashed arrow back to the caller.
- A call that was drawn earlier stays closed until you open it, and its answer lists the errors it
  can fail with. "Outline" closes every call, which leaves the calls between components.
- Clicking a step highlights its line in the spec.
- The text under a flow's name is the comment above its `fn`.
- For screenshots and for scripts that wrap the page: `?shot` lays it out without scroll areas,
  `?nospec` hides the spec, `?open=all` or `?open=none` picks what is open, `#Component.fn` picks
  the flow. The page sets `window.RENDERED` and `window.PLAN` (the drawn size) after each draw and
  fires a `skel:flow` event on `document` when the flow changes.

`skel seq --json` prints the same flow as a tree, for a renderer of your own: the lanes with their
kind, and the steps in order. A step is a `call` (with the callee's steps nested under `reply`), a
`helper` (a fn of the same component, inlined), a `group` (`if`, `else`, `match`, `catch`, `for` or
`atomic`, with one list of steps per branch), an `exit` (`return` or `fail`, with `to` naming the
lane it answers) or a `note`. Every step carries the `file` and `line` of the spec it comes from.

## Declarations

| Form | Meaning |
|---|---|
| `type Name` | Opaque type. Use one per kind of id or token. |
| `type Name { field: T, ... }` | Record. Commas between fields are optional. |
| `type Name = A \| B(x: T) \| C` | Sum type. A variant can carry fields. |
| `... transitions { A -> B \| C, ... }` | The only assignments allowed to a field of that sum type. |
| `error A, B` | Error names. |
| `import "other.skel"` | Use the declarations of another file, relative to this one. |
| `actor Name { fn ... }` | A component: a system and its functions. |
| `store Name { fn ... }` | A component that supports `atomic`. |
| `service Name { fn ... }`, `client Name { fn ... }` | Components, named for what they are. A client is drawn as a person. |
| the same component again | Declaring a component a second time, in the same file or an imported one, adds functions to it. A large service can be split by topic. |
| `const name = 15s` | A named value. |
| `fn name(p: T) -> R ! A, B` | Without a body: a fact or helper the spec takes as given. With a body: logic. |
| `entry fn ...` | Its component's public surface: an RPC, a screen action, a timer, a consumer. |
| `@ "path#text"` | Before a `type`, a component or a `fn`: the file, relative to the spec, that implements it, and a string that file must contain. |
| `@ "repo:path#text"` | The same for code in another repository. Checked when `skel check --repo repo=DIR` says where that repository is checked out, skipped otherwise. A declaration can carry several `@` lines, one per implementation. |

Types: `Bool`, `Int`, `Str`, `Time`, `Duration`, `T?` (optional), `[T]` (list), `{K: V}` (map),
`(A, B)` (tuple), and declared names. Literals: `42`, `"text"`, `true`, `750ms`, `15s`, `1m`,
`24h`, `14d`. Names of types, variants, components and errors start with a capital; values do not.

A `fn` lives at the top level or inside a component. Inside a component, a plain call
`helper(x)` finds the component's own functions first, then the top-level ones;
`Other.call(x)` crosses to another component and may only name an `entry` function when that
function has a body.

A `fn` parameter is read-only unless it is `mut`. `where p.field in A | B` after the signature
states which variants the caller must have narrowed the field to.

## Statements

| Form | Meaning |
|---|---|
| `let x = e` | Bind. `let x: T = e` annotates. |
| `let Some(x) = e else { ... }` | Bind when the pattern matches; the else block must return or fail. |
| `x.field = e`, `x = e` | Assign. |
| `if c { } else { }` | |
| `match e { A => ..., B(x) \| C => { ... } }` | Must cover every case. `match (a, b) { ... }` is a decision table. |
| `for x in list { }`, `for (k, v) in map { }` | |
| `atomic Db { ... }` | One transaction. `fail` inside it rolls back; `return` commits. Names bound inside stay visible after it. |
| `return e`, `fail NotFound "detail"` | |
| `note "text"` | Something the code does that the types do not capture. |
| `Actor.call(x)`, `helper(x)` | A call on its own line. |

Expressions: `==`, `!=`, `<`, `<=`, `>`, `>=`, `+`, `-`, `&&`, `||`, `!`, `x.field`, `map[key]`
(optional result), `list[i]`, `Variant(e)`, `Some(e)`, `None`, `Record{field: e, other}`,
`[a, b]`, `(a, b)`. `Time - Time` is a `Duration`; `Time + Duration` is a `Time`.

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

It warns about a `fn` that nothing calls and that is not `entry`.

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
- Leave out logging, metrics, retries inside clients and field-by-field copying.

## Limits

- Every imported file is loaded whole; there is no selective import and no namespace, so
  type and component names are global.
- A call is synchronous. A message that is sent and not awaited is written as a call whose
  failures are handled where it is sent.
- No generics, closures or arithmetic beyond `+` and `-`.
- A `fn` with a `mut` parameter drops what the caller knew about that argument's variants.
- The reference check is textual. Nothing verifies that the code behaves like the spec; that
  comparison is for a reviewer or a model.
