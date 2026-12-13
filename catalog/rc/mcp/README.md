# MCP tool server extension

This extension declares that an agentic workload discovers and calls tools from
an [MCP](https://modelcontextprotocol.io/) server. The initial release supports
the **Streamable HTTP** transport only. Stdio is intentionally deferred because
it has different process-lifecycle and configuration requirements.

## Usage

The following condition declares the MCP Registry server and the tools the
workload calls. `auth` records the mode an adapter must support; it does not
store credentials or perform authentication.

```yaml
kind: rc.tool_server
interface:
  type: streamable_http
  server: io.example/search
  tools: [search, fetch]
  auth: bearer
```

The corresponding Profile condition is:

```yaml
apiVersion: runtimeconditions.io/v1alpha1
kind: RuntimeConditionsProfile
metadata:
  name: support-agent
workload:
  uri: https://example.com/support-agent
extensions:
  - https://runtimeconditions.io/extensions/rc/mcp/0.1.0/runtimeconditions.extension.yaml:0.1.0
conditions:
  - name: search-server
    kind: rc.tool_server
    interface:
      type: streamable_http
      server: io.example/search
      tools: [search, fetch]
      auth: bearer
```

## Fields

- `server` is required and is the server name registered in the MCP Registry.
- `tools` is optional. When present, it lists the tool names the workload calls
  so an adapter can enforce an allowlist.
- `auth` is optional and may be `none`, `oauth`, or `bearer`. It describes the
  server's authentication mode; credentials and authentication execution are
  outside this extension.

The extension does not declare an endpoint. An adapter resolves the server and
provides the connection details needed for Streamable HTTP. It also decides how
to provision authentication and how to enforce the declared tool allowlist.

## Scope

This release covers Streamable HTTP. Stdio is deferred because it requires
separate process and configuration semantics; it can be added in a later
release without changing this release's meaning.
