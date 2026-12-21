import {randomBytes} from "node:crypto";
import type {Webview, Uri} from "vscode";
const escape = (value: string) => value.replaceAll("&","&amp;").replaceAll('"',"&quot;").replaceAll("<","&lt;");
/** Only packaged assets execute; the host relays engine requests over messages. */
export function viewerHtml(webview: Webview, assets: Uri): string {
  const root=webview.asWebviewUri(assets).toString(), nonce=randomBytes(18).toString("base64");
  return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'nonce-${nonce}' 'wasm-unsafe-eval' ${webview.cspSource}; style-src ${webview.cspSource}; connect-src ${webview.cspSource}; img-src ${webview.cspSource} data: blob:; worker-src 'none';">
<link rel="stylesheet" href="${escape(root)}/panel.css"></head>
<body><header><span id="status" role="status">Starting machine viewer…</span><button id="reload">Reload</button><button id="popout">Pop Out ↗</button></header>
<div id="viewport"><canvas id="canvas" tabindex="0" aria-label="Interactive CompuTwin machine viewer"></canvas></div>
<script nonce="${nonce}" src="${escape(root)}/viewer.js"></script>
<script nonce="${nonce}" src="${escape(root)}/panel.js" data-root="${escape(root)}"></script>
</body></html>`;
}
