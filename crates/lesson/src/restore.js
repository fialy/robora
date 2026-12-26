// In a world of its own, which the page can't see, before the page: what
// was kept goes back into its storage. Once for each opening: a page that
// loads itself again has its storage still (204), and may have emptied it.
try {
  const r = new XMLHttpRequest();
  r.open('GET', 'robora-page://page/saved', false);
  r.send();
  if (r.status === 200) for (const [k, v] of JSON.parse(r.responseText)) localStorage.setItem(k, v);
  globalThis.restored = r.status === 200 || r.status === 204;
} catch {}
// The link the person presses, as it is before the page hears of it: only
// a real press (`isTrusted`), and only that address, may open the browser.
addEventListener('click', e => {
  if (!e.isTrusted) return;
  const a = e.composedPath().find(n => n instanceof HTMLAnchorElement);
  if (a) webkit.messageHandlers.pressed.postMessage(a.href);
}, true);
