/**
 * The browser side of passkeys. The server's options and the browser's answers carry binary
 * fields as base64url text, so these helpers convert them on the way in and out.
 */

type Json = Record<string, unknown>;

function toBytes(value: string): ArrayBuffer {
    const base64 = value
        .replace(/-/g, '+')
        .replace(/_/g, '/')
        .padEnd(Math.ceil(value.length / 4) * 4, '=');
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index++) {
        bytes[index] = binary.charCodeAt(index);
    }
    return bytes.buffer;
}

function toText(buffer: ArrayBuffer | null): string | null {
    if (buffer === null) {
        return null;
    }
    let binary = '';
    for (const byte of new Uint8Array(buffer)) {
        binary += String.fromCharCode(byte);
    }
    return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

function withIds(list: unknown): unknown {
    return Array.isArray(list) ? list.map((item: Json) => ({ ...item, id: toBytes(String(item.id)) })) : list;
}

/** Whether this browser can use passkeys at all. */
export function passkeysSupported(): boolean {
    return typeof window !== 'undefined' && 'PublicKeyCredential' in window && Boolean(navigator.credentials);
}

/** The XSRF token Laravel puts in a cookie, which `fetch` doesn't send by itself. */
function xsrfToken(): string {
    const cookie = document.cookie.split('; ').find((entry) => entry.startsWith('XSRF-TOKEN='));
    return cookie ? decodeURIComponent(cookie.slice('XSRF-TOKEN='.length)) : '';
}

async function fetchOptions(url: string): Promise<Json> {
    const response = await fetch(url, {
        method: 'POST',
        headers: { accept: 'application/json', 'X-XSRF-TOKEN': xsrfToken() },
    });
    if (!response.ok) {
        throw new Error("Passkeys aren't available right now. Use your password instead.");
    }
    return (await response.json()) as Json;
}

/** True when the person closed the passkey prompt, which isn't an error to show. */
export function isCancelled(error: unknown): boolean {
    return error instanceof DOMException && (error.name === 'NotAllowedError' || error.name === 'AbortError');
}

/** Makes a new passkey and returns what the server needs to save it, as JSON text. */
export async function createPasskey(optionsUrl: string): Promise<string> {
    const { publicKey } = (await fetchOptions(optionsUrl)) as { publicKey: Json };
    const user = publicKey.user as Json;
    const credential = (await navigator.credentials.create({
        publicKey: {
            ...publicKey,
            challenge: toBytes(String(publicKey.challenge)),
            user: { ...user, id: toBytes(String(user.id)) },
            excludeCredentials: withIds(publicKey.excludeCredentials),
        } as unknown as PublicKeyCredentialCreationOptions,
    })) as PublicKeyCredential | null;
    if (!credential) {
        throw new DOMException('No passkey was made.', 'NotAllowedError');
    }
    const response = credential.response as AuthenticatorAttestationResponse;

    return JSON.stringify({
        id: credential.id,
        rawId: toText(credential.rawId),
        type: credential.type,
        extensions: credential.getClientExtensionResults(),
        response: {
            attestationObject: toText(response.attestationObject),
            clientDataJSON: toText(response.clientDataJSON),
            transports: response.getTransports?.() ?? [],
        },
    });
}

/** Asks a passkey to sign the server's challenge and returns its answer, as JSON text. */
export async function usePasskey(optionsUrl: string): Promise<string> {
    const { publicKey } = (await fetchOptions(optionsUrl)) as { publicKey: Json };
    const credential = (await navigator.credentials.get({
        publicKey: {
            ...publicKey,
            challenge: toBytes(String(publicKey.challenge)),
            allowCredentials: withIds(publicKey.allowCredentials),
        } as unknown as PublicKeyCredentialRequestOptions,
    })) as PublicKeyCredential | null;
    if (!credential) {
        throw new DOMException('No passkey answered.', 'NotAllowedError');
    }
    const response = credential.response as AuthenticatorAssertionResponse;

    return JSON.stringify({
        id: credential.id,
        rawId: toText(credential.rawId),
        type: credential.type,
        extensions: credential.getClientExtensionResults(),
        response: {
            authenticatorData: toText(response.authenticatorData),
            clientDataJSON: toText(response.clientDataJSON),
            signature: toText(response.signature),
            userHandle: toText(response.userHandle),
        },
    });
}

/** "Chrome on Mac", a starting name for a new passkey. */
export function defaultPasskeyName(): string {
    const agent = navigator.userAgent;
    const browser = [
        [/Edg/, 'Edge'],
        [/OPR|Opera/, 'Opera'],
        [/Firefox|FxiOS/, 'Firefox'],
        [/Chrome|CriOS/, 'Chrome'],
        [/Safari/, 'Safari'],
    ].find(([pattern]) => (pattern as RegExp).test(agent))?.[1];
    const system = [
        [/iPhone/, 'iPhone'],
        [/iPad/, 'iPad'],
        [/Android/, 'Android'],
        [/Mac/, 'Mac'],
        [/Windows/, 'Windows'],
        [/Linux/, 'Linux'],
    ].find(([pattern]) => (pattern as RegExp).test(agent))?.[1];

    return [browser, system].filter(Boolean).join(' on ');
}
