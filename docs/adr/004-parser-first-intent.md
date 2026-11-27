# ADR-004: Parser-first intent with LLM fallback

**Status:** Accepted — extended by ADR-009

## Context

Most music commands are short and regular. A deterministic parser is fast, testable, and predictable. An LLM handles unusual phrasing but adds latency, resource use, and a risk of hallucinated entities or unsafe output. The user wants a local LLM fallback only when resources allow.

## Decision

Try a deterministic parser first. If it returns `Unknown` or low confidence, optionally run a small semantic intent router for no-slot command paraphrases (ADR-009), then optionally call a small local LLM constrained by a JSON schema/GBNF grammar. Validate the result; reject unknown intents, URIs, shell-like strings, and low confidence. If the LLM is unavailable or invalid, ask the user to rephrase. Never let the LLM execute anything directly. The semantic router only classifies command labels; it never extracts entities.

## Consequences

- Two or three intent paths to test and log when the optional semantic router is enabled.
- Common commands stay fast and deterministic.
- The LLM is on-demand, so a resident CPU model does not violate the 300 MB idle target.
- The LLM never sees Spotify credentials or catalog URIs; the resolver owns entity mapping.
- Parser misses become measurable data for improving patterns.
- The semantic router is optional and gated by measurement; if it is disabled or unavailable, the parser + LLM path is unchanged.

## Alternatives

- **LLM-only:** simpler conceptually, but slower, less predictable, and resource-hungry.
- **Grammar-only:** fastest and safest, but brittle for natural phrasing.
- **Embedding intent router:** fast semantic middle tier for no-slot commands; adopted as an optional experiment in ADR-009, not a parser replacement.
