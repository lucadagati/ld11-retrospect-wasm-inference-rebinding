# Architecture and workflows

Diagrams are written in Mermaid and render on GitHub.

## 1. Components

```mermaid
flowchart TB
  subgraph CTL["Controller (any machine)"]
    OP["Kubernetes operator<br/>Application / Device CRs"]
    PL["Planner<br/>engine profiles + RTT + M/G/k"]
    SG["Signer<br/>manifests, bindings, peer lists"]
  end
  subgraph N1["Raspberry Pi 4 agent (aarch64)"]
    F1["Wasm function<br/>WASI-NN calls"] --> B1{{"binding cell"}}
    B1 --> E1a["built-in kernel"]
    B1 --> E1b["LiteRT worker"]
  end
  subgraph N2["VisionFive 2 agent (riscv64)"]
    F2["Wasm function<br/>WASI-NN calls"] --> B2{{"binding cell"}}
    B2 --> E2a["built-in kernel"]
  end
  subgraph N3["Coral Mini agent (aarch64 + Edge TPU)"]
    F3["Wasm function<br/>WASI-NN calls"] --> B3{{"binding cell"}}
    B3 --> E3a["TPU worker"]
    B3 --> E3b["built-in kernel"]
  end
  OP --> PL --> SG
  SG -- "mTLS 1.3, CBOR" --> N1
  SG -- "mTLS 1.3, CBOR" --> N2
  SG -- "mTLS 1.3, CBOR (via relay)" --> N3
  B1 -. "remote binding" .-> N2
  B2 -. "remote binding" .-> N3
```

A function stays on its home node. Its binding cell points to a backend: a local engine, or an engine of a peer reached over pinned mutual TLS. The planner chooses the binding, the signer authorises it, and the agent swaps the pointer without restarting the function.

## 2. Enrolment and atomic rollout

```mermaid
sequenceDiagram
  participant C as Controller
  participant A as Agent
  participant F as Wasm function
  C->>A: Hello(nonce)
  A-->>C: Enroll(key, capabilities, MAC, signature)
  Note over C: MAC checked against the certificate seen on the channel, certificate pinned
  C->>A: PutBlob(module, model files)
  C->>A: Deploy(signed manifest, sequence n)
  Note over A: verify signature, n greater than installed, blob hashes
  Note over A: stage: install models, compile, write manifest
  A->>F: health()
  F-->>A: ok
  Note over A: commit: write pointer, flush, atomic rename, swap table
  A-->>C: Deployed(n)
```

A failure before the atomic rename leaves the running version untouched. After a crash the agent reloads the version the pointer designates, falling back to the previous one, and discards half-staged state.

## 3. Call path and run-time rebinding

```mermaid
sequenceDiagram
  participant F as Wasm function
  participant H as Home agent
  participant P as Peer agent
  participant C as Controller
  F->>H: compute(tensor)
  Note over H: read the binding cell
  H->>P: NnInfer over mTLS
  Note over P: run on TPU, LiteRT or kernel
  P-->>H: output, engine time
  H-->>F: output
  loop every 200 ms
    C->>H: Stats
    H-->>C: windowed p99, errors
  end
  Note over C: two violations: probe all candidates now, pick the best
  C->>H: SetBinding(signed)
  Note over H: swap backend pointer, reset window
  F->>H: compute(tensor)
  Note over H: served by the new engine
```

## 4. Control workflow

```mermaid
flowchart LR
  A["Open-loop engine profiles<br/>(node, engine, model)"] --> P["Planner<br/>predicted p99 + queueing,<br/>search over bindings"]
  B["Paced network probes<br/>(per pair of nodes)"] --> P
  P --> D["Signed deploy / SetBinding"]
  D --> M["Monitor<br/>windowed p99, errors"]
  M -- "objective met" --> M
  M -- "violation, twice" --> R["Probe candidates now<br/>rebind to the best"]
  R --> D
  R -. "re-profile when needed" .-> A
```

## 5. Experiment and analysis pipeline

```mermaid
flowchart LR
  subgraph HW["Boards"]
    S1["profile-all, profile-open, rtt"]
    S2["exp-place, exp-failover, exp-crossover"]
    S3["crash and attack tests, cold-start and CPU-time runs"]
  end
  S1 --> J[("data/*.jsonl")]
  S2 --> J
  S3 --> J
  J --> AN["scripts/analyze.py<br/>scripts/make_tables.py"]
  AN --> T["tables, figures, macros"]
  T --> PP["paper"]
```

Set `PAPER_DIR` to choose where `analyze.py` and `make_tables.py` write their output.
