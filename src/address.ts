/** Turns what someone types into the address bar into an address to open. */

const IPV4 = /^\d+\.\d+\.\d+\.\d+$/;

/** Addresses on this computer or the local network, which rarely have https. */
function isLocal(host: string): boolean {
  if (host === "localhost" || host.endsWith(".localhost") || !/[.:]/.test(host)) return true;
  if (/^\[(::1?|f[cd].*|fe80:.*)\]$/i.test(host)) return true;
  return IPV4.test(host) && /^(0|10|127|169\.254|192\.168|172\.(1[6-9]|2\d|3[01]))\./.test(host);
}

/** The host of a typed address without a scheme, or null when it is not one. */
function typedHost(text: string): string | null {
  const authority = text.split(/[/?#]/)[0];
  const host = authority.replace(/:\d+$/, "");
  if (/[\s@]/.test(authority) || (host.includes(":") && !host.startsWith("["))) return null;
  // Browsers read "42" and "3.14" as IP addresses. People mean the number.
  if (/^[\d.]+$/.test(host) && !IPV4.test(host)) return null;
  const isAddress = /[.[]/.test(host) || host === "localhost" || host !== authority;
  return isAddress && URL.canParse(`http://${text}`) ? host.toLowerCase() : null;
}

/** Returns null for blank input. Anything that is not a web address is a search. */
export function toAddress(input: string): string | null {
  const text = input.trim();
  if (!text) return null;
  if (/^https?:\/\//i.test(text) && URL.canParse(text)) return text;
  const host = typedHost(text);
  if (host) return `${isLocal(host) ? "http" : "https"}://${text}`;
  return `https://www.google.com/search?q=${encodeURIComponent(text)}`;
}
