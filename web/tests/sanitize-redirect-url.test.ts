import { describe, expect, it } from 'vitest';
import {
  isRedirectUrlAllowedByCookieDomain,
  sanitizeRedirectUrl,
} from '../src/shared/utils/sanitizeRedirectUrl';

describe('isRedirectUrlAllowedByCookieDomain', () => {
  it.each([
    {
      name: 'exact cookie domain',
      url: 'https://example.com/path',
      domain: 'example.com',
      allowed: true,
    },
    {
      name: 'subdomain',
      url: 'https://app.example.com/path',
      domain: 'example.com',
      allowed: true,
    },
    {
      name: 'sibling domain',
      url: 'https://example.net/path',
      domain: 'example.com',
      allowed: false,
    },
    {
      name: 'suffix without a label boundary',
      url: 'https://evilexample.com/path',
      domain: 'example.com',
      allowed: false,
    },
    {
      name: 'leading dot and case-insensitive domain',
      url: 'https://APP.EXAMPLE.COM/path',
      domain: '.Example.Com',
      allowed: true,
    },
    {
      name: 'exact IPv4 address',
      url: 'https://127.0.0.1/path',
      domain: '127.0.0.1',
      allowed: true,
    },
    {
      name: 'IPv4 subdomain',
      url: 'https://app.127.0.0.1/path',
      domain: '127.0.0.1',
      allowed: false,
    },
    {
      name: 'exact IPv6 address',
      url: 'https://[2001:db8::1]/path',
      domain: '[2001:db8::1]',
      allowed: true,
    },
    {
      name: 'IPv6 domain without brackets',
      url: 'https://[2001:db8::1]/path',
      domain: '2001:db8::1',
      allowed: true,
    },
    {
      name: 'different IPv6 address',
      url: 'https://[2001:db8::2]/path',
      domain: '[2001:db8::1]',
      allowed: false,
    },
    {
      name: 'missing cookie domain',
      url: 'https://app.example.com/path',
      domain: null,
      allowed: false,
    },
  ])('$name', ({ url, domain, allowed }) => {
    expect(isRedirectUrlAllowedByCookieDomain(url, domain)).toBe(allowed);
  });
});

describe('sanitizeRedirectUrl', () => {
  it('accepts absolute http(s) urls', () => {
    expect(sanitizeRedirectUrl('https://whoami.example.com/path?a=1')).toBe(
      'https://whoami.example.com/path?a=1',
    );
    expect(sanitizeRedirectUrl('http://app.example.com/')).toBe(
      'http://app.example.com/',
    );
  });

  it.each([
    undefined,
    '',
    'javascript:alert(1)',
    'data:text/html,hi',
    '/relative/path',
    '//evil.example.com',
    'https://user:pass@example.com/',
    'https:\\\\example.com',
    'https://example.com/a b',
  ])('rejects %s', (value) => {
    expect(sanitizeRedirectUrl(value)).toBeUndefined();
  });
});
