// @ts-nocheck
// Minimal TextDecoder/TextEncoder polyfill for AudioWorkletGlobalScope,
// which doesn't provide these by default. Handles UTF-8 only —
// sufficient for wasm-bindgen's string marshalling.
if (typeof TextDecoder === 'undefined') {
    globalThis.TextDecoder = class {
        decode(bytes) {
            if (!bytes) return '';
            let result = '', i = 0;
            const len = bytes.length;
            while (i < len) {
                let byte1 = bytes[i++];
                if (byte1 < 0x80) { result += String.fromCharCode(byte1); continue; }
                let byte2 = bytes[i++];
                if ((byte1 & 0xE0) === 0xC0) {
                    result += String.fromCharCode(((byte1 & 0x1F) << 6) | (byte2 & 0x3F));
                    continue;
                }
                let byte3 = bytes[i++];
                if ((byte1 & 0xF0) === 0xE0) {
                    result += String.fromCharCode(((byte1 & 0x0F) << 12) | ((byte2 & 0x3F) << 6) | (byte3 & 0x3F));
                    continue;
                }
                let byte4 = bytes[i++];
                let cp = ((byte1 & 0x07) << 18) | ((byte2 & 0x3F) << 12) | ((byte3 & 0x3F) << 6) | (byte4 & 0x3F);
                cp -= 0x10000;
                result += String.fromCharCode(0xD800 + (cp >> 10), 0xDC00 + (cp & 0x3FF));
            }
            return result;
        }
    };
}
if (typeof TextEncoder === 'undefined') {
    globalThis.TextEncoder = class {
        encode(str) {
            const bytes = [];
            for (let i = 0; i < str.length; i++) {
                let code = str.charCodeAt(i);
                if (code < 0x80) bytes.push(code);
                else if (code < 0x800) bytes.push(0xC0 | (code >> 6), 0x80 | (code & 0x3F));
                else bytes.push(0xE0 | (code >> 12), 0x80 | ((code >> 6) & 0x3F), 0x80 | (code & 0x3F));
            }
            return new Uint8Array(bytes);
        }
    };
}
