// Only absolute http(s) URLs without credentials are accepted, so the value
// from the `r` query parameter (forward auth) cannot be used for `javascript:`
// or similar schemes.
export const sanitizeRedirectUrl = (value?: string | null): string | undefined => {
  if (!value || /[\\\s]/.test(value)) return undefined;
  try {
    const url = new URL(value);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return undefined;
    if (url.username || url.password) return undefined;
    return url.href;
  } catch {
    return undefined;
  }
};

export const isRedirectUrlAllowedByCookieDomain = (
  redirectUrl: string,
  cookieDomain?: string | null,
): boolean => {
  if (!cookieDomain) return false;
  const domain = cookieDomain.startsWith('.') ? cookieDomain.slice(1) : cookieDomain;
  const normalizedDomain = domain.toLowerCase();
  if (!normalizedDomain || normalizedDomain.startsWith('.')) return false;

  let url: URL;
  try {
    url = new URL(redirectUrl);
  } catch {
    return false;
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return false;
  if (url.username || url.password) return false;

  const hostname = url.hostname.toLowerCase();
  if (isIpAddress(normalizedDomain)) {
    return normalizeIpAddress(hostname) === normalizeIpAddress(normalizedDomain);
  }
  if (isIpAddress(hostname)) return false;
  return hostname === normalizedDomain || hostname.endsWith(`.${normalizedDomain}`);
};

const isIpAddress = (host: string) =>
  host.includes(':') || /^(?:\d{1,3}\.){3}\d{1,3}$/.test(host);

const normalizeIpAddress = (host: string) =>
  host.startsWith('[') && host.endsWith(']') ? host.slice(1, -1) : host;
