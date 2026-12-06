import React from 'react';
import { Check, Copy, RefreshCw } from 'lucide-react';
import { toast } from '@/store/toastStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { usePlatform } from '@/platform';
import { Badge, Button, cn } from '@/components/ui';
import { useStudioTr } from '@/pages/studio/studioUtils';

/* -------------------------------------------------------------------------- */
/* Common Admin Page Chrome                                                   */
/* -------------------------------------------------------------------------- */

export interface AdminPageHeaderProps {
  title: string;
  subtitle?: string;
  icon?: React.ReactNode;
  badge?: React.ReactNode;
  actions?: React.ReactNode;
  className?: string;
}

export function AdminPageHeader({
  title,
  subtitle,
  icon,
  badge,
  actions,
  className,
}: AdminPageHeaderProps) {
  return (
    <header
      className={cn(
        'flex shrink-0 flex-wrap items-center justify-between gap-4 border-b border-border-subtle bg-bg-surface px-6 py-4 transition-colors',
        className,
      )}
    >
      <div className="flex items-center gap-3.5 min-w-0">
        {icon && (
          <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-accent-soft text-accent border border-accent/20 shadow-xs">
            {icon}
          </div>
        )}
        <div className="min-w-0">
          <div className="flex items-center gap-2.5 flex-wrap">
            <h1 className="text-lg font-semibold tracking-tight text-text-primary truncate leading-snug">
              {title}
            </h1>
            {badge}
          </div>
          {subtitle && (
            <p className="text-[13px] text-text-secondary truncate mt-1 leading-relaxed">
              {subtitle}
            </p>
          )}
        </div>
      </div>
      {actions && <div className="flex items-center gap-2.5 flex-wrap">{actions}</div>}
    </header>
  );
}

export function FieldLabel({
  children,
  required,
  htmlFor,
  hint,
}: {
  children: React.ReactNode;
  required?: boolean;
  htmlFor?: string;
  hint?: string;
}) {
  return (
    <div className="flex items-baseline justify-between gap-2 mb-2">
      <label htmlFor={htmlFor} className="text-[13px] font-medium text-text-secondary">
        {children}
        {required && <span className="text-status-err ml-0.5">*</span>}
      </label>
      {hint && <span className="text-xs text-text-muted">{hint}</span>}
    </div>
  );
}

export function CopyInlineButton({
  value,
  label,
  size = 'xs',
}: {
  value: string;
  label?: string;
  size?: 'xs' | 'icon-sm';
}) {
  const platform = usePlatform();
  const tr = useStudioTr();
  const [copied, setCopied] = React.useState(false);

  const handleCopy = async () => {
    try {
      await platform.copyToClipboard(value);
      setCopied(true);
      toast.success(
        tr('Copied to clipboard', '已复制到剪贴板'),
        value.length > 80 ? `${value.slice(0, 80)}…` : value,
      );
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      toast.error(tr('Copy failed', '复制失败'));
    }
  };

  return (
    <Button
      size={size}
      variant="ghost"
      onClick={() => void handleCopy()}
      title={tr(`Copy ${label ?? value}`, `复制 ${label ?? value}`)}
      leftIcon={
        copied ? <Check className="h-3.5 w-3.5 text-status-ok" /> : <Copy className="h-3.5 w-3.5" />
      }
    >
      {size !== 'icon-sm' && (label ?? (copied ? tr('Copied', '已复制') : tr('Copy', '复制')))}
    </Button>
  );
}

export function RefreshButton({
  loading,
  onClick,
  label,
}: {
  loading?: boolean;
  onClick: () => void;
  label?: string;
}) {
  const tr = useStudioTr();
  const resolvedLabel = label === undefined ? tr('Refresh', '刷新') : label;
  return (
    <Button
      size="sm"
      variant="secondary"
      onClick={onClick}
      leftIcon={<RefreshCw className={cn('h-3.5 w-3.5', loading && 'animate-spin')} />}
    >
      {resolvedLabel}
    </Button>
  );
}

export function StatusPill({
  enabled,
  trueLabel,
  falseLabel,
}: {
  enabled: boolean;
  trueLabel?: string;
  falseLabel?: string;
}) {
  const tr = useStudioTr();
  const resolvedTrueLabel = trueLabel === undefined ? tr('Enabled', '已启用') : trueLabel;
  const resolvedFalseLabel = falseLabel === undefined ? tr('Disabled', '已禁用') : falseLabel;
  return (
    <Badge variant={enabled ? 'success' : 'secondary'} dot>
      {enabled ? resolvedTrueLabel : resolvedFalseLabel}
    </Badge>
  );
}

/* -------------------------------------------------------------------------- */
/* Formatting & Crypto Utilities (100% Offline)                               */
/* -------------------------------------------------------------------------- */

export function formatTimestamp(iso?: string | null): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const locale = useWorkbenchStore.getState().locale === 'zh-CN' ? 'zh-CN' : 'en-US';
  return d.toLocaleString(locale, {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}

export function formatUptime(secs?: number): string {
  if (secs === undefined || !Number.isFinite(secs) || secs < 0) return '—';
  const days = Math.floor(secs / 86400);
  const hours = Math.floor((secs % 86400) / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  const rem = Math.floor(secs % 60);
  if (days > 0) return `${days}d ${hours}h ${mins}m`;
  if (hours > 0) return `${hours}h ${mins}m ${rem}s`;
  if (mins > 0) return `${mins}m ${rem}s`;
  return `${rem}s`;
}

export function createIdempotencyKey(prefix: string): string {
  const rand =
    typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID()
      : `${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
  return `${prefix}-${rand}`;
}

/**
 * Compute SHA-256 hex digest of a Blob/File or Uint8Array completely offline.
 * Uses Web Crypto API when available, falling back to a deterministic pure-TS SHA-256 implementation
 * for non-HTTPS LAN/desktop origins where `crypto.subtle` may be unavailable.
 */
export async function computeSha256Hex(input: Blob | Uint8Array): Promise<string> {
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(await input.arrayBuffer());

  if (typeof crypto !== 'undefined' && crypto.subtle) {
    try {
      const digest = await crypto.subtle.digest('SHA-256', new Uint8Array(bytes));
      return Array.from(new Uint8Array(digest))
        .map((b) => b.toString(16).padStart(2, '0'))
        .join('');
    } catch {
      // Fallback below
    }
  }

  return sha256PureTs(bytes);
}

const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function sha256PureTs(data: Uint8Array): string {
  const bitLen = data.length * 8;
  const paddedLen = Math.ceil((data.length + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLen);
  padded.set(data);
  padded[data.length] = 0x80;
  const view = new DataView(padded.buffer);
  view.setUint32(paddedLen - 8, Math.floor(bitLen / 0x100000000), false);
  view.setUint32(paddedLen - 4, bitLen >>> 0, false);

  let h0 = 0x6a09e667;
  let h1 = 0xbb67ae85;
  let h2 = 0x3c6ef372;
  let h3 = 0xa54ff53a;
  let h4 = 0x510e527f;
  let h5 = 0x9b05688c;
  let h6 = 0x1f83d9ab;
  let h7 = 0x5be0cd19;

  const w = new Uint32Array(64);
  for (let offset = 0; offset < paddedLen; offset += 64) {
    for (let i = 0; i < 16; i++) {
      w[i] = view.getUint32(offset + i * 4, false);
    }
    for (let i = 16; i < 64; i++) {
      const w15 = w[i - 15] ?? 0;
      const w2 = w[i - 2] ?? 0;
      const s0 = ((w15 >>> 7) | (w15 << 25)) ^ ((w15 >>> 18) | (w15 << 14)) ^ (w15 >>> 3);
      const s1 = ((w2 >>> 17) | (w2 << 15)) ^ ((w2 >>> 19) | (w2 << 13)) ^ (w2 >>> 10);
      w[i] = ((w[i - 16] ?? 0) + s0 + (w[i - 7] ?? 0) + s1) >>> 0;
    }

    let a = h0;
    let b = h1;
    let c = h2;
    let d = h3;
    let e = h4;
    let f = h5;
    let g = h6;
    let h = h7;

    for (let i = 0; i < 64; i++) {
      const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const temp1 = (h + S1 + ch + (SHA256_K[i] ?? 0) + (w[i] ?? 0)) >>> 0;
      const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const temp2 = (S0 + maj) >>> 0;

      h = g;
      g = f;
      f = e;
      e = (d + temp1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (temp1 + temp2) >>> 0;
    }

    h0 = (h0 + a) >>> 0;
    h1 = (h1 + b) >>> 0;
    h2 = (h2 + c) >>> 0;
    h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0;
    h5 = (h5 + f) >>> 0;
    h6 = (h6 + g) >>> 0;
    h7 = (h7 + h) >>> 0;
  }

  return [h0, h1, h2, h3, h4, h5, h6, h7]
    .map((v) => v.toString(16).padStart(8, '0'))
    .join('');
}

/* -------------------------------------------------------------------------- */
/* Polygon WKT <-> GeoJSON Converters (for Spatial ACL Fence Drawer)          */
/* -------------------------------------------------------------------------- */

export type LngLatCoord = [number, number];

export function ringToPolygonWkt(points: LngLatCoord[]): string {
  if (points.length < 3) return '';
  const first = points[0];
  const last = points[points.length - 1];
  if (!first || !last) return '';
  const closed =
    first[0] === last[0] && first[1] === last[1] ? points : [...points, first];
  const pairs = closed.map(([x, y]) => `${Number(x.toFixed(6))} ${Number(y.toFixed(6))}`);
  return `POLYGON ((${pairs.join(', ')}))`;
}

export function ringToPolygonGeoJson(points: LngLatCoord[]): string {
  if (points.length < 3) return '';
  const first = points[0];
  const last = points[points.length - 1];
  if (!first || !last) return '';
  const closed =
    first[0] === last[0] && first[1] === last[1] ? points : [...points, first];
  return JSON.stringify(
    {
      type: 'Polygon',
      coordinates: [closed.map(([x, y]) => [Number(x.toFixed(6)), Number(y.toFixed(6))])],
    },
    null,
    2,
  );
}

export function parsePolygonWktToRing(wkt: string): LngLatCoord[] | null {
  const trimmed = wkt.trim();
  if (!trimmed) return [];
  // Support optional SRID=...; prefix and POLYGON ((x y, ...))
  const withoutSrid = trimmed.replace(/^SRID=\d+;/i, '').trim();
  const match = /^POLYGON\s*\(\(\s*([^()]+)\s*\)/i.exec(withoutSrid);
  if (!match || !match[1]) return null;
  const coords: LngLatCoord[] = [];
  for (const part of match[1].split(',')) {
    const tokens = part.trim().split(/\s+/);
    if (tokens.length < 2) return null;
    const x = Number(tokens[0]);
    const y = Number(tokens[1]);
    if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
    coords.push([x, y]);
  }
  if (coords.length >= 4) {
    const first = coords[0];
    const last = coords[coords.length - 1];
    if (first && last && first[0] === last[0] && first[1] === last[1]) {
      coords.pop();
    }
  }
  return coords.length >= 3 ? coords : null;
}

export function parsePolygonGeoJsonToRing(raw: string): LngLatCoord[] | null {
  const trimmed = raw.trim();
  if (!trimmed) return [];
  try {
    const parsed = JSON.parse(trimmed) as {
      type?: string;
      coordinates?: unknown;
      geometry?: { type?: string; coordinates?: unknown };
      features?: Array<{ geometry?: { type?: string; coordinates?: unknown } }>;
    };
    const geom =
      parsed.type === 'Feature'
        ? parsed.geometry
        : parsed.type === 'FeatureCollection'
          ? parsed.features?.[0]?.geometry
          : parsed;
    if (!geom || (geom.type !== 'Polygon' && geom.type !== 'MultiPolygon')) return null;
    const ringRaw =
      geom.type === 'Polygon'
        ? (geom.coordinates as unknown[][])?.[0]
        : (geom.coordinates as unknown[][][])?.[0]?.[0];
    if (!Array.isArray(ringRaw)) return null;
    const coords: LngLatCoord[] = [];
    for (const pt of ringRaw) {
      if (!Array.isArray(pt) || pt.length < 2) return null;
      const x = Number(pt[0]);
      const y = Number(pt[1]);
      if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
      coords.push([x, y]);
    }
    if (coords.length >= 4) {
      const first = coords[0];
      const last = coords[coords.length - 1];
      if (first && last && first[0] === last[0] && first[1] === last[1]) {
        coords.pop();
      }
    }
    return coords.length >= 3 ? coords : null;
  } catch {
    return null;
  }
}

export function buildEntityFingerprint(input: unknown): string {
  const text = JSON.stringify(input ?? {});
  // Fast deterministic 64-bit FNV-1a pair for catalog diff hashing
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b9;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    h1 ^= c;
    h1 = Math.imul(h1, 0x01000193) >>> 0;
    h2 ^= (c + i) & 0xff;
    h2 = Math.imul(h2, 0x85ebca6b) >>> 0;
  }
  return `${h1.toString(16).padStart(8, '0')}${h2.toString(16).padStart(8, '0')}`;
}
