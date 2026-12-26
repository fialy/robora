// In the same world: everything in the page's storage, as text. Null
// until `restore.js` has put back what was kept, so an empty page never
// takes its place.
(() => {
  if (globalThis.restored !== true) return null;
  const all = [];
  for (let i = 0; i < localStorage.length; i++) {
    const k = localStorage.key(i);
    all.push([k, localStorage.getItem(k)]);
  }
  all.sort((a, b) => (a[0] < b[0] ? -1 : 1));
  return JSON.stringify(all);
})()
