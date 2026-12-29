// Runs a script in a page of the browser under test: node page.mjs <ports> <title or address> <script>.
const [list, wanted, script] = process.argv.slice(2);
const ports = list.split(',').filter(Boolean);
const pages = (await Promise.all(ports.map((port) => fetch(`http://127.0.0.1:${port}/json`).then((r) => r.json()).catch(() => [])))).flat();
const page = pages.find((p) => p.type === 'page' && new RegExp(wanted, 'i').test(`${p.title} ${p.url}`));
if (!page) {
  console.error(`There is no page "${wanted}" among: ${pages.map((p) => p.title || p.url.slice(0, 60)).join(' | ') || `none, with ${ports.length} ports`}`);
  process.exit(1);
}
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((done, failed) => { socket.onopen = done; socket.onerror = failed; });
const reply = new Promise((done) => { socket.onmessage = (m) => done(JSON.parse(m.data)); });
socket.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params: { expression: script, awaitPromise: true, returnByValue: true, userGesture: true } }));
const { result, error } = await reply;
if (error || result.exceptionDetails) {
  console.error(JSON.stringify(error ?? result.exceptionDetails.exception?.description ?? result.exceptionDetails.text));
  process.exit(1);
}
console.log(result.result.value ?? '');
process.exit(0);
