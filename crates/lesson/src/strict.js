// In every frame, before the page: what could reach the network or the
// microphone past the page's policy is gone.
for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'RTCDataChannel', 'SpeechRecognition', 'webkitSpeechRecognition', 'WebTransport'])
  Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false });
