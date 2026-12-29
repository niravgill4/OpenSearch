(() => {
  if (window.top !== window || !window.isSecureContext) return;
  const post = window.chrome?.webview
    ? window.chrome.webview.postMessage.bind(window.chrome.webview)
    : window.webkit?.messageHandlers?.passkeys?.postMessage.bind(window.webkit.messageHandlers.passkeys);
  if (!post) return;
  const container = navigator.credentials ?? {};
  const native = {
    create: container.create?.bind(container),
    get: container.get?.bind(container),
  };
  const { stringify } = JSON;
  const waiting = new Map();
  let last = 0;

  const text = (data) => {
    const bytes = ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : new Uint8Array(data);
    let out = '';
    for (const byte of bytes) out += String.fromCharCode(byte);
    return btoa(out).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '');
  };
  const bytes = (data) => Uint8Array.from(atob(data.replaceAll('-', '+').replaceAll('_', '/')), (c) => c.charCodeAt(0)).buffer;
  const ids = (list) => [...(list ?? [])].map((c) => text(c.id));

  // Made to look like what the browser itself would return, so that sites accept it.
  const dress = (type, values, methods) => {
    const out = type ? Object.create(type.prototype) : {};
    for (const [name, value] of Object.entries(values)) Object.defineProperty(out, name, { value, enumerable: true });
    for (const [name, value] of Object.entries(methods)) Object.defineProperty(out, name, { value });
    return out;
  };
  const credential = (done) => {
    const made = 'attestationObject' in done;
    const response = made
      ? dress(window.AuthenticatorAttestationResponse, {
        clientDataJSON: bytes(done.clientDataJSON),
        attestationObject: bytes(done.attestationObject),
      }, {
        getAuthenticatorData: () => bytes(done.authenticatorData),
        getPublicKey: () => bytes(done.publicKey),
        getPublicKeyAlgorithm: () => done.publicKeyAlgorithm,
        getTransports: () => ['hybrid', 'internal'],
      })
      : dress(window.AuthenticatorAssertionResponse, {
        clientDataJSON: bytes(done.clientDataJSON),
        authenticatorData: bytes(done.authenticatorData),
        signature: bytes(done.signature),
        userHandle: bytes(done.userHandle),
      }, {});
    const extensions = made && done.credProps ? { credProps: { rk: true } } : {};
    return dress(window.PublicKeyCredential, {
      id: done.id, rawId: bytes(done.id), type: 'public-key', authenticatorAttachment: 'platform', response,
    }, {
      getClientExtensionResults: () => extensions,
      toJSON: () => ({
        id: done.id,
        rawId: done.id,
        type: 'public-key',
        authenticatorAttachment: 'platform',
        clientExtensionResults: extensions,
        response: made
          ? {
            clientDataJSON: done.clientDataJSON,
            attestationObject: done.attestationObject,
            authenticatorData: done.authenticatorData,
            publicKey: done.publicKey,
            publicKeyAlgorithm: done.publicKeyAlgorithm,
            transports: ['hybrid', 'internal'],
          }
          : {
            clientDataJSON: done.clientDataJSON,
            authenticatorData: done.authenticatorData,
            signature: done.signature,
            userHandle: done.userHandle,
          },
      }),
    });
  };

  Object.defineProperty(window, '__NAME__', {
    value: (number, answer) => {
      const wait = waiting.get(number);
      if (!wait) return;
      waiting.delete(number);
      if (answer.system) {
        if (wait.native) wait.native().then(wait.resolve, wait.reject);
        else wait.reject(new DOMException('No passkey is available.', 'NotAllowedError'));
      } else if (answer.done) {
        wait.resolve(credential({ ...answer.done, credProps: wait.credProps }));
      } else if (answer.error === 'TypeError') {
        wait.reject(new TypeError('The request is not valid.'));
      } else {
        wait.reject(new DOMException('The request was not completed.', answer.error));
      }
    },
  });

  const ask = (kind, options, request) => new Promise((resolve, reject) => {
    const { signal } = options;
    if (signal?.aborted) return reject(signal.reason);
    const number = ++last;
    const again = native[kind];
    waiting.set(number, { resolve, reject, native: again && (() => again(options)), credProps: options.publicKey.extensions?.credProps });
    signal?.addEventListener('abort', () => {
      if (!waiting.delete(number)) return;
      post(stringify({ kind: 'withdraw', number }));
      reject(signal.reason);
    }, { once: true });
    post(stringify({ kind, number, ...request }));
  });

  const create = async function create(options) {
    const key = options?.publicKey;
    if (!key) return native.create ? native.create(options) : null;
    return ask('create', options, {
      challenge: text(key.challenge),
      rpId: key.rp?.id ?? null,
      rpName: String(key.rp?.name ?? ''),
      userId: text(key.user.id),
      userName: String(key.user.name || key.user.displayName || ''),
      algorithms: [...(key.pubKeyCredParams ?? [])].map((p) => Number(p.alg)),
      excluded: ids(key.excludeCredentials),
      verification: String(key.authenticatorSelection?.userVerification ?? 'preferred'),
      attachment: String(key.authenticatorSelection?.authenticatorAttachment ?? ''),
    });
  };
  const get = async function get(options) {
    const key = options?.publicKey;
    if (!key) return native.get ? native.get(options) : null;
    return ask('get', options, {
      challenge: text(key.challenge),
      rpId: key.rpId ?? null,
      allowed: ids(key.allowCredentials),
      verification: String(key.userVerification ?? 'preferred'),
      quiet: options.mediation === 'conditional',
    });
  };
  if (!navigator.credentials) Object.defineProperty(navigator, 'credentials', { value: container, configurable: true });
  Object.defineProperty(container, 'create', { value: create, configurable: true, writable: true });
  Object.defineProperty(container, 'get', { value: get, configurable: true, writable: true });
  if (!window.PublicKeyCredential) {
    Object.defineProperty(window, 'PublicKeyCredential', { value: class PublicKeyCredential {}, configurable: true, writable: true });
  }
  const yes = async () => true;
  for (const name of ['isUserVerifyingPlatformAuthenticatorAvailable', 'isConditionalMediationAvailable']) {
    Object.defineProperty(window.PublicKeyCredential, name, { value: yes, configurable: true, writable: true });
  }
})();
