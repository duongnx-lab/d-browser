if (window.__dbread) return true;
const art = new Readability(document.cloneNode(true), { serializer: (e) => e, charThreshold: 300 }).parse();
if (!art || !art.content || (art.textContent || "").trim().length < 200) return false;
const el = (t, c, ...k) => {
  const e = document.createElement(t);
  if (c) e.className = c;
  e.append(...k.filter(Boolean));
  return e;
};
const host = el("div"), root = host.attachShadow({ mode: "closed" }), css = new CSSStyleSheet(), page = new CSSStyleSheet();
host.setAttribute("style", "all:initial;display:block");
css.replaceSync(`
:host{color-scheme:var(--cs)}
main{box-sizing:border-box;max-width:var(--w);margin:0 auto;padding:56px 24px 120px;font:var(--s)/1.68 var(--f);color:var(--ink);overflow-wrap:break-word}
header{margin-bottom:1.6em;padding-bottom:1.1em;border-bottom:1px solid var(--line)}
header p{margin:.7em 0 0;font-size:.78em;color:var(--mute)}
h1{font-size:1.85em;line-height:1.22;letter-spacing:-.012em;margin:0;text-wrap:balance}
h2,h3,h4{line-height:1.3;margin:1.7em 0 .5em}h2{font-size:1.32em}h3{font-size:1.14em}h4{font-size:1em}
p{margin:0 0 1.05em}a{color:var(--acc);text-underline-offset:.16em;text-decoration-thickness:1px}
img,video,svg,canvas{max-width:100%;height:auto;border-radius:6px}figure{margin:1.5em 0}figcaption{font-size:.8em;color:var(--mute);margin-top:.5em;line-height:1.5}
iframe,embed,object{max-width:100%}
blockquote{margin:1.4em 0;padding:0 0 0 1.1em;border-left:3px solid var(--line);color:var(--mute)}
pre,code{font-family:"Cascadia Mono",Consolas,monospace;font-size:.88em}pre{overflow:auto;padding:14px 16px;border-radius:8px;background:var(--box);line-height:1.5}
.t{overflow-x:auto;margin:1.4em 0}table{border-collapse:collapse;font-size:.86em;line-height:1.45}td,th{border:1px solid var(--line);padding:.5em .7em;vertical-align:top;text-align:left}
hr{border:0;border-top:1px solid var(--line);margin:2em 0}ul,ol{padding-left:1.4em;margin:0 0 1.05em}li{margin:.3em 0}
::selection{background:var(--acc);color:var(--bg)}`);
root.adoptedStyleSheets = [css];
const T = {
  light: ["#fbfbf9", "#1c2421", "#5d6a65", "#d9dedb", "#0a6b5c", "#f0f2ef", "light"],
  sepia: ["#f5ecd9", "#3d3225", "#7a6a54", "#dccdb0", "#8a4b12", "#ece0c8", "light"],
  dark: ["#171c1d", "#d6dedb", "#93a19c", "#343d3f", "#5fd3ba", "#212829", "dark"],
};
const mq = matchMedia("(prefers-color-scheme:dark)");
let cur = LOOK;
const look = (o) => {
  cur = o;
  const c = T[o.theme] || T[mq.matches ? "dark" : "light"], s = host.style;
  ["bg", "ink", "mute", "line", "acc", "box", "cs"].forEach((k, i) => s.setProperty("--" + k, c[i]));
  s.setProperty("--s", o.size + "px");
  s.setProperty("--w", o.width + 48 + "px");
  s.setProperty("--f", o.font === "serif" ? 'Georgia,Cambria,"Times New Roman",serif' : '"Segoe UI Variable Text","Segoe UI",system-ui,sans-serif');
  page.replaceSync(`body{display:none!important}html{background:${c[0]}!important;overflow:auto!important;height:auto!important;width:auto!important;margin:0!important;padding:0!important;filter:none!important;transform:none!important}`);
};
const retheme = () => look(cur);
mq.addEventListener("change", retheme);
for (const e of [art.content, ...art.content.querySelectorAll("*")]) {
  for (const a of [...e.attributes]) if (/^on/i.test(a.name) || a.name === "style" || a.name === "class" || a.name === "id") e.removeAttribute(a.name);
}
art.content.querySelectorAll("script,style,link,form,input,button,select,textarea").forEach((e) => e.remove());
art.content.querySelectorAll("table").forEach((t) => { const w = el("div", "t"); t.replaceWith(w); w.append(t) });
art.content.querySelectorAll("img").forEach((i) => { i.loading = "lazy"; i.removeAttribute("width"); i.removeAttribute("height") });
const words = art.textContent.trim().split(/\s+/).length;
const when = art.publishedTime && !isNaN(new Date(art.publishedTime)) ? new Date(art.publishedTime).toLocaleDateString(document.documentElement.lang || undefined) : "";
const info = [art.siteName || location.hostname.replace(/^www\./, ""), (art.byline || "").trim().slice(0, 120), when, MIN.replace("{}", Math.max(1, Math.round(words / 230)))].filter(Boolean).join(" · ");
const lang = art.lang || document.documentElement.lang;
const main = el("main", "", el("header", "", el("h1", "", art.title || document.title), el("p", "", info)), document.adoptNode(art.content));
if (lang) main.lang = lang;
root.append(main);
const top = scrollY, sheets = [...document.adoptedStyleSheets];
document.querySelectorAll("video,audio").forEach((v) => v.pause());
look(LOOK);
document.adoptedStyleSheets = [...sheets, page];
document.documentElement.append(host);
scrollTo({ top: 0, behavior: "instant" });
Object.defineProperty(window, "__dbread", { configurable: true, value: { look, close() {
  host.remove();
  mq.removeEventListener("change", retheme);
  document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== page);
  delete window.__dbread;
  scrollTo({ top, behavior: "instant" });
} } });
return true;
