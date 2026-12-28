import { ExternalLink } from "lucide-react";
import { useState } from "react";
import { type Group, useApi } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { CodeBlock, Notice } from "./common";
import { NewKey } from "./new-key";
import { Button } from "./ui/button";
import { Select } from "./ui/controls";
import { Dialog, SheetContent } from "./ui/dialog";

type Step = { text: string; code?: string };
type Client = { id: string; name: string; cloud?: boolean; docs: string; key?: (c: Ctx) => Step[]; oauth?: (c: Ctx) => Step[] };
type Ctx = { url: string; name: string; token: string };
const json = (v: unknown) => JSON.stringify(v, null, 2);

/** Written from each client's own documentation, read in December 2026. */
export const clients: Client[] = [
  {
    id: "claude-code",
    name: "Claude Code",
    docs: "https://code.claude.com/docs/en/mcp",
    key: (c) => [
      { text: mark("Run this in a terminal:"), code: `claude mcp add --transport http ${c.name} ${c.url} --header "Authorization: Bearer ${c.token}"` },
      { text: mark("Or, to share it with a project, put this in .mcp.json and set HKMCP_TOKEN in your environment:"), code: json({ mcpServers: { [c.name]: { type: "http", url: c.url, headers: { Authorization: "Bearer ${HKMCP_TOKEN}" } } } }) },
    ],
    oauth: (c) => [
      { text: mark("Run this in a terminal:"), code: `claude mcp add --transport http ${c.name} ${c.url}` },
      { text: mark("Then type /mcp in Claude Code, choose the server and sign in to this hub.") },
    ],
  },
  {
    id: "claude",
    name: "Claude (web, desktop, phone)",
    cloud: true,
    docs: "https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp",
    oauth: (c) => [
      { text: mark("In Claude, open Settings, Connectors, and add a custom connector with this address:"), code: c.url },
      { text: mark("Press Connect, sign in to this hub and approve.") },
    ],
  },
  {
    id: "chatgpt",
    name: "ChatGPT",
    cloud: true,
    docs: "https://developers.openai.com/api/docs/mcp",
    oauth: (c) => [
      { text: mark("On chatgpt.com, open Plugins, press the plus button and add a custom MCP server. What you see depends on your plan and your workspace's rules.") },
      { text: mark("Use this address and choose OAuth:"), code: c.url },
      { text: mark("Sign in to this hub and approve.") },
    ],
  },
  {
    id: "hermes",
    name: "Hermes Agent",
    docs: "https://hermes-agent.nousresearch.com/docs/user-guide/features/mcp",
    key: (c) => [
      { text: mark("Add the key to ~/.hermes/.env:"), code: `HKMCP_TOKEN=${c.token}` },
      { text: mark("Add this to ~/.hermes/config.yaml:"), code: `mcp_servers:\n  ${c.name}:\n    url: "${c.url}"\n    headers:\n      Authorization: "Bearer \${env:HKMCP_TOKEN}"` },
      { text: mark("Type /reload mcp in Hermes, or start it again.") },
    ],
    oauth: (c) => [
      { text: mark("Add this to ~/.hermes/config.yaml:"), code: `mcp_servers:\n  ${c.name}:\n    url: "${c.url}"\n    auth: oauth` },
      { text: mark("Type /reload mcp in Hermes, or start it again.") },
    ],
  },
  {
    id: "cursor",
    name: "Cursor",
    docs: "https://cursor.com/docs/mcp",
    key: (c) => [
      { text: mark("Put this in ~/.cursor/mcp.json, or in .cursor/mcp.json for one project, and set HKMCP_TOKEN in your environment:"), code: json({ mcpServers: { [c.name]: { url: c.url, headers: { Authorization: "Bearer ${env:HKMCP_TOKEN}" } } } }) },
      { text: mark("The value to set:"), code: `HKMCP_TOKEN=${c.token}` },
    ],
    oauth: (c) => [
      { text: mark("Put this in ~/.cursor/mcp.json:"), code: json({ mcpServers: { [c.name]: { url: c.url } } }) },
      { text: mark("Open Cursor's MCP settings and sign in when it asks.") },
    ],
  },
  {
    id: "vscode",
    name: "VS Code",
    docs: "https://code.visualstudio.com/docs/copilot/customization/mcp-servers",
    key: (c) => [
      {
        text: mark("Put this in .vscode/mcp.json, or run “MCP: Open User Configuration”. VS Code asks for the key once and keeps it safe:"),
        code: json({ inputs: [{ type: "promptString", id: "hkmcp-token", description: "HKMCP Hub API key", password: true }], servers: { [c.name]: { type: "http", url: c.url, headers: { Authorization: "Bearer ${input:hkmcp-token}" } } } }),
      },
      { text: mark("The key to paste:"), code: c.token },
    ],
    oauth: (c) => [{ text: mark("Put this in .vscode/mcp.json, start the server and sign in when VS Code asks:"), code: json({ servers: { [c.name]: { type: "http", url: c.url } } }) }],
  },
  {
    id: "other",
    name: "Other",
    docs: "https://modelcontextprotocol.io/docs/learn/client-concepts",
    key: (c) => [
      { text: mark("Any client that supports Streamable HTTP works with this address and header:"), code: `${c.url}\nAuthorization: Bearer ${c.token}` },
      { text: mark("Many clients read this format:"), code: json({ mcpServers: { [c.name]: { type: "http", url: c.url, headers: { Authorization: `Bearer ${c.token}` } } } }) },
    ],
    oauth: (c) => [{ text: mark("Give the client this address. It finds the sign-in page by itself:"), code: c.url }],
  },
];

export function Connect({ group, onClose }: { group: Group; onClose: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const [id, setId] = useState("claude-code");
  const [way, setWay] = useState<"key" | "oauth">("key");
  const [token, setToken] = useState("");
  const [creating, setCreating] = useState(false);
  const state = useApi<any>(can("admin") ? "/settings" : null).data;
  const client = clients.find((c) => c.id === id)!;
  const mode = client[way] ? way : client.key ? "key" : "oauth";
  const name = group.slug ? `hkmcp-${group.slug}` : "hkmcp";
  const steps = client[mode]!({ url: group.url, name, token: token || "YOUR_API_KEY" });
  const host = new URL(group.url);
  const local = /^(localhost|127\.|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|\[?::1)|\.local$/.test(host.hostname);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent title={t("Connect a client to “{name}”", { name: group.name })} description={<span className="ltr break-all">{group.url}</span>}>
        <div className="space-y-5">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Select aria-label={t("Client")} value={id} onChange={setId} options={clients.map((c) => ({ value: c.id, label: c.id === "other" ? t("Another client") : c.name }))} />
            <Select
              aria-label={t("How it signs in")}
              value={mode}
              onChange={(v) => setWay(v as "key" | "oauth")}
              options={[...(client.key ? [{ value: "key", label: t("With an API key") }] : []), ...(client.oauth ? [{ value: "oauth", label: t("By signing in to this hub (OAuth)") }] : [])]}
            />
          </div>
          {client.cloud && (host.protocol !== "https:" || local) && (
            <Notice tone="warning">
              {t("{name} connects from the internet, so it needs a public https address with a trusted certificate. This hub's address is not one. Set up a reverse proxy or tunnel, then enter the public address in Settings, Network.", { name: client.name })}
            </Notice>
          )}
          {!client.cloud && state?.settings.network.tls === "self_signed" && <Notice tone="warning">{t("The hub uses its own certificate. Most clients refuse it until you add it to the trusted certificates on your computer.")}</Notice>}
          {mode === "oauth" && state && !state.settings.security.oauth_enabled && <Notice tone="warning">{t("Signing in with OAuth is off in Settings, Security.")}</Notice>}
          {mode === "key" && !token && can("operator") && (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border p-3 text-sm">
              <span>{t("The examples need an API key for this endpoint.")}</span>
              <Button size="sm" onClick={() => setCreating(true)}>
                {t("Create a key")}
              </Button>
            </div>
          )}
          {token && <Notice>{t("Your new key is filled in below. It is not shown again after you close this.")}</Notice>}
          <ol className="space-y-4">
            {steps.map((s, i) => (
              <li key={i} className="space-y-2">
                <p className="text-sm">
                  <span className="me-1.5 font-semibold">{i + 1}.</span>
                  {t(s.text)}
                </p>
                {s.code && <CodeBlock code={s.code} />}
              </li>
            ))}
          </ol>
          <a href={client.docs} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-1.5 text-sm text-primary underline-offset-4 hover:underline">
            {t("The client's own guide")} <ExternalLink className="size-3.5" />
          </a>
        </div>
        {creating && (
          <NewKey
            group={group.id}
            onClose={() => setCreating(false)}
            onCreated={(k) => {
              setToken(k);
              setCreating(false);
            }}
          />
        )}
      </SheetContent>
    </Dialog>
  );
}
