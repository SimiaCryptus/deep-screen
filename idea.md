* Task execution service  
* Sorta like:  
  * Makefiles  
  * Jenkins  
  * Every build/ci tool  
* But:  
  * For agents via api and mcp  
  * For humans via nice html ui  
  * For observability and audit trailing  
  * For local use  
* Think:  
  * `screen` for agents  
  * A system log manager  
  * Decouples command authorization from the agentic platform of choice  
  * A nice UI to build/test your projects from (without AI)

Yes. I was matching on **feature overlap rather than architectural boundaries**.

Your proposal is narrower than those systems, and that narrowness is intentional.

You're not building:

* A workflow definition language.  
* A DAG scheduler.  
* A CI/CD pipeline engine.  
* An agent orchestration framework.  
* A sandbox manager.  
* A distributed job scheduler.

You're building an **execution service**.

## **The distinction**

Consider a Makefile:

build:  
    npm run build  
test:  
    npm test  
deploy:  
    ./deploy.sh

Your service doesn't need to understand Make's dependency semantics.

It needs to execute `make build`, supervise that process, and expose its lifecycle to multiple clients.

Likewise, if an agent wants to execute a Python script, the service doesn't need to understand Python.

If a workflow engine wants to execute a step, it can be another client.

**Workflow engines sit above your service, not inside it.**

## **The actual abstraction**

I'd reduce the core to four things:

### **1\. Execution**

An invocation with:

* Command and arguments  
* Working directory  
* Environment  
* Requesting identity  
* Authorization decision  
* Process identity  
* Lifecycle state  
* Exit status

### **2\. Supervision**

* Start  
* Observe  
* Stream output  
* Send input, where supported  
* Signal  
* Terminate  
* Wait  
* Retrieve historical output

### **3\. Authorization**

A policy decision about whether a particular principal can perform a particular operation.

Crucially, **authorization is not sandboxing**.

The service can execute under ordinary operating-system permissions. It doesn't have to create containers or virtual environments.

### **4\. Audit**

An append-only record of requests, decisions, executions, and outcomes.

The log is independent of the client that initiated the execution.

## **This changes which existing tools are relevant**

The better comparisons are probably:

| Tool | Relevant mechanism | What's missing |
| ----- | ----- | ----- |
| `systemd-run` | Transient process execution and supervision | Agent-facing API and unified developer UI |
| `supervisord` | Process lifecycle management | Per-request execution authorization and audit |
| `tmux` / `screen` | Persistent sessions and reattachment | Structured execution records and APIs |
| `at` | Detached command execution | Rich observability and interactive control |
| `sudo` / `doas` | Independent command authorization | Process supervision and execution history |
| `script` | Terminal session recording | Execution service and authorization |
| `systemd-journald` | Centralized structured logs | Execution lifecycle management |

These are **mechanical analogues**, not claims that they already implement your entire interface.

And they reveal something useful: your project is effectively combining a small subset of established operating-system facilities behind a consistent API.

## **An even cleaner boundary**

I would avoid requiring predefined tasks.

The primitive operation could simply be:

{  
  "command": \["npm", "test"\],  
  "cwd": "/projects/example",  
  "env": {},  
  "interactive": false  
}

The service evaluates policy and either rejects the request or creates an execution.

A Makefile, package.json, or shell script remains responsible for defining what the command means.

The service is responsible for what happens when it runs.

Predefined commands could be an optional policy mechanism, not a workflow language.

## **The interesting design tension**

I think the genuinely difficult part is **how much process supervision belongs in the service**.

For example:

* Should a completed execution remain queryable indefinitely?  
* Should a process survive the client disconnecting?  
* Should it survive the execution daemon restarting?  
* Can multiple clients observe the same live process?  
* Can an authorized human take control of an agent-started interactive session?  
* Should an agent be able to discover executions started by another agent?

Those questions define the service much more than task dependencies or workflow syntax.

And they point toward a more precise description:

> **A local process execution and supervision daemon with API-based access control, persistent observability, and human/agent interfaces.**

That's substantially different from Dagu or Windmill.

It also suggests that the closest prior art may be found among **process supervisors, terminal multiplexers, privileged execution brokers, and job-control APIs**, rather than automation platforms.

I'd shift the prior-art search in that direction.

Ah, **that's the central value proposition.**

You're solving a problem that becomes particularly nasty with agentic development: **agents inherit an environment without inheriting its operational history.**

An agent starts a development server, launches a background build, changes some environment variables, or leaves a process holding a port.

Its conversation ends.

Another agent arrives and has no idea:

* Why port 3000 is occupied.  
* Whether the process using it is important.  
* Who started it.  
* What command launched it.  
* Whether it's safe to terminate.  
* Whether a previous build failed halfway through.  
* Whether something is still running from three agent sessions ago.

The operating system knows *what is running*. It generally doesn't know *why it was started*.

And the agent's conversation history might explain why, but that history isn't necessarily available to the next agent.

**Your service bridges that gap.**

## **The execution log is not just logging**

It's a persistent operational memory shared across agents.

I'd distinguish three records:

**1\. Intent**

* Who requested execution?  
* From which agent/session?  
* What were they attempting?  
* Which project were they working on?  
* What command and parameters did they submit?

**2\. Lifecycle**

* When did the process start?  
* What process group does it belong to?  
* Is it still running?  
* What children did it create?  
* What signals did it receive?  
* What was its exit status?  
* Who terminated it?

**3\. Consequences**

* What output did it produce?  
* What errors occurred?  
* Which resources did it acquire?  
* What artifacts did it create?  
* What state might remain after termination?

That third category is especially important, but it requires care: process supervision alone cannot reliably determine every filesystem, network, or external side effect. The service should distinguish observed consequences from declared or inferred ones.

## **The feature I'd put front and center**

Not `execute_command`.

**`inspect_environment`**, or perhaps `get_operational_history`.

An agent entering a workspace should be able to ask:

> What's currently running here, what happened previously, and what state did earlier agents leave behind?

And receive something like:

{  
  "workspace": "/projects/example",  
  "active\_executions": \[  
	{  
  	"id": "exec-142",  
  	"command": "npm run dev",  
  	"started\_by": "agent-session-17",  
  	"started\_at": "2026-12-25T14:00:00Z",  
  	"pid": 8124,  
  	"ports": \[3000\],  
  	"status": "running"  
	}  
  \],  
  "recent\_failures": \[  
	{  
  	"id": "exec-139",  
  	"command": "npm test",  
  	"exit\_code": 1,  
  	"log\_reference": "logs/exec-139"  
	}  
  \]  
}

The example is illustrative, not observed data.

Now a new agent can reason about the environment instead of blindly modifying it.

## **There's a deeper implication**

**The execution service becomes the authoritative historian of agent-initiated processes.**

Not the agent framework.

Not the conversation transcript.

Not the workflow engine.

And crucially, not the operating system alone.

It also creates a natural place to enforce ownership semantics:

* An agent can terminate its own executions.  
* Another agent can inspect them.  
* Terminating another agent's execution might require authorization.  
* A human can inspect and override.  
* Abandoned executions remain identifiable.

The service can preserve provenance even after the original agent disappears.

One important limitation: it can only be authoritative about executions it supervises. Processes launched outside the service would need separate discovery or instrumentation, and should be marked as externally observed rather than attributed to an agent without evidence.

## **I'd change the product description**

Previously:

> A local process execution and supervision daemon with API-based access control.

Now:

> **A persistent execution supervisor and operational audit service for environments shared by humans and AI agents.**

The distinction is meaningful.

You're not primarily trying to make agents better at running commands.

**You're trying to prevent agents from leaving an environment full of unexplained state for whoever comes next.**

That's a substantially stronger problem to solve, and it explains why workflow engines and sandbox managers are the wrong comparison category.

Ah, so the DAG isn't a predefined workflow. **It's an incrementally constructed execution graph, with the agent modifying it as work progresses.**

And importantly, the service owns the execution graph independently of the agent's lifetime.

That makes the system considerably more interesting.

## **1\. Dynamic execution graphs**

An agent submits an operation:

{  
  "command": \["npm", "run", "build"\],  
  "on\_success": {  
	"command": \["npm", "test"\]  
  },  
  "on\_failure": {  
	"command": \["npm", "run", "diagnostics"\]  
  }  
}

The service executes the build and follows the appropriate branch.

The agent doesn't need to remain connected.

But unlike a conventional workflow engine, the graph isn't necessarily complete when execution begins.

The agent can subsequently say:

* Add another operation after the tests.  
* Replace the failure handler.  
* Cancel this pending operation.  
* Run two operations concurrently after the build.  
* Wait until either operation finishes.

**The graph is mutable, but its execution history is immutable.**

That distinction is important. You can change what happens next without rewriting what already happened.

## **2\. Event-driven interaction**

Your polling example suggests another first-class abstraction: an event cursor.

For example:

{  
  "operation": "poll",  
  "after\_event": 1842,  
  "timeout\_ms": 30000  
}

The service waits up to 30 seconds and returns newly available events.

Possible events:

* `execution.started`  
* `execution.stdout`  
* `execution.stderr`  
* `execution.succeeded`  
* `execution.failed`  
* `execution.cancelled`  
* `execution.timeout`  
* `execution.authorization_denied`

The cursor makes event consumption resumable.

An agent can disconnect, return later, and continue from its previous position without losing the intervening history.

It also avoids forcing every agent platform to support streaming connections.

## **3\. The graph should be a graph of execution records**

I'd distinguish:

* **Operation:** A requested action, possibly pending.  
* **Execution:** An actual attempt to perform that action.  
* **Dependency:** A condition under which an operation becomes eligible.  
* **Event:** An immutable observation about what happened.

That distinction allows retries without pretending the original execution never happened.

For example, a failed operation can produce a second execution attempt while retaining the first attempt's logs, identity, and failure reason.

## **4\. The interesting concurrency problem**

Suppose Agent A starts a build.

Agent B subsequently attaches a test operation to its success.

Agent C attaches a deployment operation to the same success.

Meanwhile, the build finishes.

What happens?

You need a well-defined transaction boundary between:

1. Modifying the graph.  
2. Evaluating dependency conditions.  
3. Scheduling eligible operations.

Otherwise, follow-up operations can be missed or scheduled twice.

I'd use transactional graph mutations with monotonically increasing revisions.

A mutation against an already-completed operation should evaluate its condition immediately against the recorded outcome.

That way, attaching a success handler one millisecond after completion has the same logical effect as attaching it one millisecond before completion, assuming authorization and other constraints permit it.

## **5\. The real architecture**

I now see three tightly coupled responsibilities:

**Execution supervisor**

* Owns processes.  
* Controls their lifecycle.  
* Captures output.  
* Tracks ownership.

**Dynamic dependency scheduler**

* Maintains the evolving execution graph.  
* Evaluates conditions.  
* Launches eligible operations.  
* Handles retries and cancellations.

**Durable event journal**

* Records every operation and state transition.  
* Preserves provenance.  
* Supports cursor-based polling.  
* Makes history available to future agents.

Then REST, MCP, CLI, and HTML are simply interfaces to the same underlying state.

The dynamic graph doesn't need a separate workflow language. Its structure emerges from ordinary API operations.

---

### **One particularly useful consequence**

An agent could submit a build, register success and failure continuations, and then terminate its session.

Another agent could arrive later, inspect the graph, and understand not only what happened, but **what the previous agent intended to happen next**.

That is substantially richer than process logs.

It's persistent operational intent.

And I think that's the defining idea here:

**A durable, dynamically extensible execution graph whose nodes are supervised processes and whose edges encode authorized follow-up actions, with an immutable event history shared across agents and humans.**

The system isn't orchestrating agents. It's maintaining the operational state that agents collaborate through.

