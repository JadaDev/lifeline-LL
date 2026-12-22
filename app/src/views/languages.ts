import { HighlightStyle, LanguageSupport, StreamLanguage, StreamParser } from "@codemirror/language";
import type { Extension } from "@codemirror/state";
import { tags as t } from "@lezer/highlight";

// Each language is loaded when a file first needs it, so none slows down the start of the app.
type Language = { title: string; load: () => Promise<Extension> };
const mode = (title: string, get: () => Promise<StreamParser<any>>): Language => ({ title, load: async () => new LanguageSupport(StreamLanguage.define(await get())) });
const script = (title: string, config: { jsx?: boolean; typescript?: boolean }): Language => ({ title, load: async () => (await import("@codemirror/lang-javascript")).javascript(config) });

/** Logs have no grammar. Times, levels and quoted text are what the eye looks for. */
const log: StreamParser<null> = {
  name: "log",
  token(s) {
    if (s.match(/^\d{4}[-/.]\d\d[-/.]\d\d([T ]\d\d:\d\d(:\d\d)?([.,]\d+)?(Z|[+-]\d\d:?\d\d)?)?/) || s.match(/^\d\d:\d\d:\d\d([.,]\d+)?/)) return "comment";
    if (s.match(/^(fatal|critical|crit|emerg|alert|error|err|failed|failure|panic|exception)\b/i)) return "invalid";
    if (s.match(/^(warning|warn)\b/i)) return "keyword";
    if (s.match(/^(notice|info|debug|trace)\b/i)) return "atom";
    if (s.match(/^"([^"\\]|\\.)*"/)) return "string";
    if (s.match(/^\d+(\.\d+)*\b/)) return "number";
    if (!s.match(/^\w+/)) s.next();
    return null;
  },
};

const LANGUAGES = {
  text: { title: "Plain text", load: async () => [] },
  log: mode("Log", async () => log),
  sql: { title: "SQL", load: async () => (await import("@codemirror/lang-sql")).sql() },
  markdown: { title: "Markdown", load: async () => (await import("@codemirror/lang-markdown")).markdown() },
  php: { title: "PHP", load: async () => (await import("@codemirror/lang-php")).php() },
  css: { title: "CSS", load: async () => (await import("@codemirror/lang-css")).css() },
  javascript: script("JavaScript", { jsx: true }),
  typescript: script("TypeScript", { typescript: true }),
  tsx: script("TypeScript", { typescript: true, jsx: true }),
  json: { title: "JSON", load: async () => (await import("@codemirror/lang-json")).json() },
  html: { title: "HTML", load: async () => (await import("@codemirror/lang-html")).html() },
  xml: { title: "XML", load: async () => (await import("@codemirror/lang-xml")).xml() },
  yaml: { title: "YAML", load: async () => (await import("@codemirror/lang-yaml")).yaml() },
  python: { title: "Python", load: async () => (await import("@codemirror/lang-python")).python() },
  shell: mode("Shell", async () => (await import("@codemirror/legacy-modes/mode/shell")).shell),
  powershell: mode("PowerShell", async () => (await import("@codemirror/legacy-modes/mode/powershell")).powerShell),
  settings: mode("Settings", async () => (await import("@codemirror/legacy-modes/mode/properties")).properties),
  nginx: mode("nginx", async () => (await import("@codemirror/legacy-modes/mode/nginx")).nginx),
  toml: mode("TOML", async () => (await import("@codemirror/legacy-modes/mode/toml")).toml),
  docker: mode("Dockerfile", async () => (await import("@codemirror/legacy-modes/mode/dockerfile")).dockerFile),
} satisfies Record<string, Language>;
type Id = keyof typeof LANGUAGES;

const ENDINGS: Record<string, Id> = {};
const add = (id: Id, endings: string) => endings.split(" ").forEach((e) => (ENDINGS[e] = id));
add("log", "log out err");
add("sql", "sql ddl dml pgsql mysql");
add("markdown", "md markdown mdx");
add("php", "php phtml php3 php4 php5 php7 php8 inc");
add("css", "css scss less");
add("javascript", "js mjs cjs jsx");
add("typescript", "ts mts cts");
add("tsx", "tsx");
add("json", "json jsonc json5 map webmanifest");
add("html", "html htm xhtml vue tpl twig");
add("xml", "xml svg xsl xslt xsd rss plist csproj vbproj props targets resx wsdl config manifest nuspec");
add("yaml", "yaml yml");
add("python", "py pyw pyi");
add("shell", "sh bash zsh ksh profile bashrc zshrc");
add("powershell", "ps1 psm1 psd1");
add("settings", "ini conf cfg cnf properties env inf reg rdp service timer socket mount desktop htaccess gitconfig editorconfig npmrc");
add("toml", "toml");
add("docker", "dockerfile");

export function languageOf(path: string): Language {
  const name = (path.split(/[\\/]/).pop() ?? "").toLowerCase();
  // "/etc/nginx" keeps files without an ending, and Windows servers have "C:\nginx".
  if (/[\\/]nginx[\\/]/i.test(path) && (/\.conf$/.test(name) || !name.includes("."))) return LANGUAGES.nginx;
  // Rotated and backed-up files: "error.log.1", "wp-config.php.bak". Also ".env.local" and "Dockerfile".
  const parts = name.split(".").filter((p) => !/^(\d+|bak|old|orig|save|dist|sample|example|default|disabled|local|prod|production|dev)$/.test(p));
  return LANGUAGES[ENDINGS[parts[parts.length - 1]] ?? "text"];
}

/** Colours come from styles.css, so the light and dark themes both work without a reload. */
export const colours = HighlightStyle.define([
  { tag: [t.comment, t.meta, t.processingInstruction], color: "var(--code-comment)" },
  { tag: [t.keyword, t.modifier, t.operatorKeyword, t.controlKeyword, t.moduleKeyword], color: "var(--code-keyword)" },
  { tag: [t.string, t.special(t.string), t.regexp, t.attributeValue], color: "var(--code-string)" },
  { tag: [t.number, t.bool, t.null, t.atom, t.unit, t.color], color: "var(--code-number)" },
  { tag: [t.propertyName, t.attributeName, t.definition(t.variableName), t.special(t.variableName)], color: "var(--code-name)" },
  { tag: [t.tagName, t.typeName, t.className, t.namespace, t.standard(t.name)], color: "var(--code-type)" },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.labelName], color: "var(--code-function)" },
  { tag: t.heading, color: "var(--code-keyword)", fontWeight: "600" },
  { tag: [t.link, t.url], color: "var(--code-function)", textDecoration: "underline" },
  { tag: t.strong, fontWeight: "600" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strikethrough, textDecoration: "line-through" },
  { tag: t.invalid, color: "var(--bad)", fontWeight: "500" },
]);
