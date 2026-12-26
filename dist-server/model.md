# Deep Screen — Execution Graph & Operational Memory Model

## Core Entities

1. **Operation:** A requested action and node in a dynamic DAG. Pending operations are mutable; settled operations (`succeeded`, `failed`, `cancelled`, `denied`) are immutable.
2. **Execution:** A concrete OS process attempt for an Operation. Retries create new Execution rows (`attempt = 1, 2, ...`) while preserving prior attempts and their logs.
3. **DependencyEdge:** Directed edge `(from_op_id -> to_op_id, condition)` supporting `on_success`, `on_failure`, `on_settled`, `on_cancelled`, and `on_exit_code:N` with `all` (AND) or `any` (OR) join semantics.
4. **Event:** Append-only immutable operational record with global monotonic sequence number (`seq`) for resumable cursor polling.

## Transactional Concurrency Invariant

Every graph mutation (`submit_operation`, `attach_continuation`, `cancel_operation`, `decide_approval`) and execution settlement executes inside a serialized SQLite `BEGIN IMMEDIATE` transaction. Attaching a continuation to an already-settled operation evaluates its condition immediately against the recorded outcome within the same transaction, guaranteeing no missed or duplicate dispatches.
