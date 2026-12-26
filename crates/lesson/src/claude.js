// window.claude as claude.ai gives it to a page: only `sample.json`, with
// a plain question. The answer and the refusal come back as data.
(() => {
  const handler = window.webkit.messageHandlers.ask;
  const post = handler.postMessage.bind(handler);
  const parse = JSON.parse;
  const fail = (code, message) => ({ code, message });
  const json = async input => {
    if (typeof input !== 'string') throw fail('invalid_request', 'Only a plain question works here.');
    let reply;
    try { reply = await post(input); } catch { throw fail('upstream_error', 'The question did not come through.'); }
    if (reply.code) throw fail(reply.code, 'Robora did not get an answer.');
    return parse(reply.json);
  };
  const sample = async () => { throw fail('capability_removed', 'Only sample.json works here.'); };
  sample.json = json;
  Object.freeze(sample);
  const use = async name => name === 'sample' ? sample : null;
  Object.defineProperty(window, 'claude', { value: Object.freeze({ use }), writable: false, configurable: false });
})();
