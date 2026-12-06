/**
 * Clean-room Visual Style Model, Thematic Classification Algorithms
 * (Equal Interval / Quantile / Jenks Natural Breaks / Unique Values),
 * Offline Cartographic Color Ramps, and SLD 1.0 / SLD 1.1 / MapLibre JSON Generators.
 *
 * Dual-licensed Apache-2.0 OR MIT. 100% offline — zero external URLs.
 */

import type { ConversionIssue, StyleConversionReport, StyleFormat } from '@/api/types';

/* -------------------------------------------------------------------------- */
/* Visual Style Editor Configuration Model                                    */
/* -------------------------------------------------------------------------- */

export type SymbolizerKind = 'polygon' | 'line' | 'point' | 'raster';
export type MarkShape = 'circle' | 'square' | 'triangle' | 'star' | 'cross';
export type DashPreset = 'solid' | 'dashed' | 'dotted' | 'dashdot';
export type FillPatternPreset = 'none' | 'hatch-45' | 'crosshatch' | 'dots' | 'grid';
export type RasterColorMapType = 'ramp' | 'intervals' | 'values';

export interface RasterColorStop {
  id: string;
  value: number;
  color: string;
  label: string;
  opacity: number;
}

export interface VisualStyleConfig {
  symbolizerKind: SymbolizerKind;

  // Fill & Texture Pattern
  fillEnabled: boolean;
  fillColor: string;
  fillOpacity: number;
  fillPattern?: FillPatternPreset;
  fillPatternColor?: string;
  fillPatternSize?: number;

  // Stroke
  strokeEnabled: boolean;
  strokeColor: string;
  strokeWidth: number;
  strokeOpacity: number;
  strokeDash: DashPreset;
  strokeLineCap: 'butt' | 'round' | 'square';
  strokeLineJoin: 'miter' | 'round' | 'bevel';

  // Point Mark
  markShape: MarkShape;
  markSize: number;
  markRotation: number;
  markFillColor: string;
  markStrokeColor: string;
  markStrokeWidth: number;

  // Text Label & Halo
  labelEnabled: boolean;
  labelField: string;
  labelFontSize: number;
  labelColor: string;
  labelFontFamily: string;
  labelOffsetY: number;
  haloEnabled: boolean;
  haloColor: string;
  haloRadius: number;

  // Raster ColorMap
  rasterType: RasterColorMapType;
  rasterOpacity: number;
  rasterStops: RasterColorStop[];

  // OGC Scale Denominator Bounds (0 = unbounded)
  minScaleDenominator: number;
  maxScaleDenominator: number;
}

export const DEFAULT_VISUAL_STYLE: VisualStyleConfig = {
  symbolizerKind: 'polygon',
  fillEnabled: true,
  fillColor: '#38bdf8',
  fillOpacity: 0.45,
  fillPattern: 'none',
  fillPatternColor: '#0284c7',
  fillPatternSize: 8,
  strokeEnabled: true,
  strokeColor: '#0284c7',
  strokeWidth: 1.5,
  strokeOpacity: 0.95,
  strokeDash: 'solid',
  strokeLineCap: 'round',
  strokeLineJoin: 'round',
  markShape: 'circle',
  markSize: 8,
  markRotation: 0,
  markFillColor: '#f97316',
  markStrokeColor: '#ffffff',
  markStrokeWidth: 1.5,
  labelEnabled: false,
  labelField: 'name',
  labelFontSize: 12,
  labelColor: '#f8fafc',
  labelFontFamily: 'Noto Sans CJK SC',
  labelOffsetY: 12,
  haloEnabled: true,
  haloColor: '#0f172a',
  haloRadius: 1.5,
  rasterType: 'ramp',
  rasterOpacity: 1,
  rasterStops: [
    { id: 'stop-1', value: 0, color: '#1d4ed8', label: '0 m (Low)', opacity: 1 },
    { id: 'stop-2', value: 250, color: '#22c55e', label: '250 m', opacity: 1 },
    { id: 'stop-3', value: 800, color: '#eab308', label: '800 m', opacity: 1 },
    { id: 'stop-4', value: 1800, color: '#b45309', label: '1800 m', opacity: 1 },
    { id: 'stop-5', value: 3500, color: '#f8fafc', label: '3500 m (Peak)', opacity: 1 },
  ],
  minScaleDenominator: 0,
  maxScaleDenominator: 50_000_000,
};

/* -------------------------------------------------------------------------- */
/* Offline Cartographic Color Ramps                                           */
/* -------------------------------------------------------------------------- */

export interface ColorRampPreset {
  id: string;
  name: string;
  category: 'sequential' | 'diverging' | 'terrain' | 'qualitative';
  colors: string[];
}

export const COLOR_RAMPS: readonly ColorRampPreset[] = [
  {
    id: 'viridis',
    name: 'Viridis',
    category: 'sequential',
    colors: ['#440154', '#3b528b', '#21918c', '#5ec962', '#fde725'],
  },
  {
    id: 'plasma',
    name: 'Plasma',
    category: 'sequential',
    colors: ['#0d0887', '#6a00a8', '#b12a90', '#e16462', '#fca636', '#f0f921'],
  },
  {
    id: 'blues',
    name: 'Ocean Blues',
    category: 'sequential',
    colors: ['#eff6ff', '#bfdbfe', '#60a5fa', '#2563eb', '#1e3a8a'],
  },
  {
    id: 'greens',
    name: 'Forest Greens',
    category: 'sequential',
    colors: ['#f0fdf4', '#bbf7d0', '#4ade80', '#16a34a', '#14532d'],
  },
  {
    id: 'orrd',
    name: 'Sunset OrRd',
    category: 'sequential',
    colors: ['#fff7ed', '#fed7aa', '#fb923c', '#ea580c', '#9a3412'],
  },
  {
    id: 'rdylgn',
    name: 'RdYlGn',
    category: 'diverging',
    colors: ['#d73027', '#fc8d59', '#fee08b', '#91cf60', '#1a9850'],
  },
  {
    id: 'rdbu',
    name: 'Cool-Warm RdBu',
    category: 'diverging',
    colors: ['#b2182b', '#ef8a62', '#f7f7f7', '#67a9cf', '#2166ac'],
  },
  {
    id: 'spectral',
    name: 'Spectral',
    category: 'diverging',
    colors: ['#9e0142', '#f46d43', '#fee08b', '#66c2a5', '#5e4fa2'],
  },
  {
    id: 'terrain',
    name: 'Hypsometric DEM',
    category: 'terrain',
    colors: ['#1d4ed8', '#22c55e', '#eab308', '#b45309', '#f8fafc'],
  },
  {
    id: 'qualitative',
    name: 'Categorical 10',
    category: 'qualitative',
    colors: [
      '#38bdf8',
      '#f97316',
      '#22c55e',
      '#a855f7',
      '#ef4444',
      '#eab308',
      '#ec4899',
      '#14b8a6',
      '#6366f1',
      '#84cc16',
    ],
  },
] as const;

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace('#', '');
  const full = clean.length === 3 ? clean.split('').map((c) => c + c).join('') : clean;
  const num = Number.parseInt(full, 16);
  if (Number.isNaN(num)) return [56, 189, 248];
  return [(num >> 16) & 255, (num >> 8) & 255, num & 255];
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (n: number) => Math.max(0, Math.min(255, Math.round(n)));
  return `#${[clamp(r), clamp(g), clamp(b)].map((v) => v.toString(16).padStart(2, '0')).join('')}`;
}

export function interpolateColorRamp(
  rampColors: readonly string[],
  count: number,
  reverse = false,
): string[] {
  const src = reverse ? [...rampColors].reverse() : [...rampColors];
  if (src.length === 0) return Array.from({ length: count }, () => '#38bdf8');
  if (count <= 1) return [src[0] ?? '#38bdf8'];
  const out: string[] = [];
  for (let i = 0; i < count; i += 1) {
    const t = i / (count - 1);
    const pos = t * (src.length - 1);
    const lo = Math.floor(pos);
    const hi = Math.min(src.length - 1, Math.ceil(pos));
    const frac = pos - lo;
    const c1 = hexToRgb(src[lo] ?? '#38bdf8');
    const c2 = hexToRgb(src[hi] ?? '#38bdf8');
    out.push(
      rgbToHex(
        c1[0] + (c2[0] - c1[0]) * frac,
        c1[1] + (c2[1] - c1[1]) * frac,
        c1[2] + (c2[2] - c1[2]) * frac,
      ),
    );
  }
  return out;
}

/* -------------------------------------------------------------------------- */
/* Thematic Classification Algorithms (Equal / Quantile / Jenks / Unique)     */
/* -------------------------------------------------------------------------- */

export type ClassificationMethod = 'equal_interval' | 'quantile' | 'jenks' | 'unique';

export interface ThematicClassRule {
  id: string;
  label: string;
  color: string;
  min?: number;
  max?: number;
  exactValue?: string;
  count?: number;
}

export function computeEqualIntervalBreaks(values: number[], classes: number): number[] {
  if (values.length === 0) return [0, 100];
  const min = Math.min(...values);
  const max = Math.max(...values);
  if (min === max) return [min, max];
  const k = Math.max(2, Math.min(12, Math.round(classes)));
  const step = (max - min) / k;
  const breaks: number[] = [];
  for (let i = 0; i <= k; i += 1) {
    breaks.push(Number((min + step * i).toFixed(4)));
  }
  return breaks;
}

export function computeQuantileBreaks(values: number[], classes: number): number[] {
  if (values.length === 0) return [0, 100];
  const sorted = [...values].sort((a, b) => a - b);
  const k = Math.max(2, Math.min(12, Math.round(classes)));
  const breaks: number[] = [sorted[0] ?? 0];
  for (let i = 1; i < k; i += 1) {
    const idx = Math.min(sorted.length - 1, Math.floor((i * sorted.length) / k));
    breaks.push(Number((sorted[idx] ?? 0).toFixed(4)));
  }
  breaks.push(sorted[sorted.length - 1] ?? 0);
  return breaks;
}

/**
 * Fisher-Jenks Natural Breaks optimization minimizing within-class variance (SSD).
 * Clean-room DP implementation with uniform stratified downsampling above 400 pts
 * to guarantee instant interactive UI response.
 */
export function computeJenksNaturalBreaks(values: number[], classes: number): number[] {
  if (values.length === 0) return [0, 100];
  const sortedFull = [...values].sort((a, b) => a - b);
  const k = Math.max(2, Math.min(12, Math.round(classes), sortedFull.length));
  if (sortedFull.length <= k) {
    return sortedFull;
  }

  // Downsample deterministically if very large so O(n^2 * k) stays < 15ms
  const maxSample = 320;
  let data = sortedFull;
  if (sortedFull.length > maxSample) {
    data = [];
    for (let i = 0; i < maxSample; i += 1) {
      const idx = Math.round((i * (sortedFull.length - 1)) / (maxSample - 1));
      data.push(sortedFull[idx] ?? 0);
    }
  }

  const n = data.length;
  const lowerClassLimits: number[][] = Array.from({ length: n + 1 }, () =>
    Array.from({ length: k + 1 }, () => 1),
  );
  const varianceCombinations: number[][] = Array.from({ length: n + 1 }, () =>
    Array.from({ length: k + 1 }, () => Infinity),
  );

  for (let i = 1; i <= k; i += 1) {
    const row1 = lowerClassLimits[1];
    const vRow1 = varianceCombinations[1];
    if (row1) row1[i] = 1;
    if (vRow1) vRow1[i] = 0;
  }

  for (let l = 2; l <= n; l += 1) {
    let sum = 0;
    let sumSquares = 0;
    let w = 0;
    const vRowL = varianceCombinations[l];
    const lclRowL = lowerClassLimits[l];
    if (!vRowL || !lclRowL) continue;

    for (let m = 1; m <= l; m += 1) {
      const lowerIdx = l - m + 1;
      const val = data[lowerIdx - 1] ?? 0;
      w += 1;
      sum += val;
      sumSquares += val * val;
      const variance = Math.max(0, sumSquares - (sum * sum) / w);
      const prevIdx = lowerIdx - 1;

      if (prevIdx !== 0) {
        const vPrev = varianceCombinations[prevIdx];
        if (vPrev) {
          for (let j = 2; j <= k; j += 1) {
            const candidate = variance + (vPrev[j - 1] ?? Infinity);
            if ((vRowL[j] ?? Infinity) >= candidate) {
              lclRowL[j] = lowerIdx;
              vRowL[j] = candidate;
            }
          }
        }
      }
    }

    lclRowL[1] = 1;
    vRowL[1] = Math.max(0, sumSquares - (sum * sum) / w);
  }

  const breaks: number[] = Array.from({ length: k + 1 }, () => 0);
  breaks[k] = data[n - 1] ?? 0;
  breaks[0] = data[0] ?? 0;

  let countNum = k;
  let kCursor = n;
  while (countNum >= 2) {
    const row = lowerClassLimits[kCursor];
    const splitIdx = (row?.[countNum] ?? 1) - 1;
    breaks[countNum - 1] = Number((data[Math.max(0, splitIdx)] ?? 0).toFixed(4));
    kCursor = Math.max(1, splitIdx);
    countNum -= 1;
  }

  return breaks;
}

export function buildThematicClasses(opts: {
  method: ClassificationMethod;
  values: unknown[];
  numClasses: number;
  rampColors: readonly string[];
  reverseRamp?: boolean;
}): ThematicClassRule[] {
  const { method, values, numClasses, rampColors, reverseRamp = false } = opts;

  if (method === 'unique') {
    const counts = new Map<string, number>();
    for (const v of values) {
      if (v === null || v === undefined || v === '') continue;
      const key = String(v);
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    const entries = Array.from(counts.entries())
      .sort((a, b) => b[1] - a[1])
      .slice(0, Math.max(2, Math.min(16, numClasses)));

    const palette = interpolateColorRamp(rampColors, Math.max(entries.length, 2), reverseRamp);
    return entries.map(([val, count], idx) => ({
      id: `cls-${idx}`,
      label: val,
      exactValue: val,
      count,
      color: palette[idx % palette.length] ?? '#38bdf8',
    }));
  }

  const nums = values
    .map((v) => (typeof v === 'number' ? v : Number(v)))
    .filter((v) => Number.isFinite(v));

  const sampleNums = nums.length > 0 ? nums : [0, 10, 25, 50, 75, 100];
  const breaks =
    method === 'equal_interval'
      ? computeEqualIntervalBreaks(sampleNums, numClasses)
      : method === 'quantile'
        ? computeQuantileBreaks(sampleNums, numClasses)
        : computeJenksNaturalBreaks(sampleNums, numClasses);

  const classCount = Math.max(1, breaks.length - 1);
  const palette = interpolateColorRamp(rampColors, classCount, reverseRamp);
  const rules: ThematicClassRule[] = [];

  for (let i = 0; i < classCount; i += 1) {
    const min = breaks[i] ?? 0;
    const max = breaks[i + 1] ?? min;
    const count = sampleNums.filter((n) =>
      i === classCount - 1 ? n >= min && n <= max : n >= min && n < max,
    ).length;
    rules.push({
      id: `cls-${i}`,
      label: `${min.toLocaleString()} – ${max.toLocaleString()}`,
      min,
      max,
      count,
      color: palette[i] ?? '#38bdf8',
    });
  }

  return rules;
}

export function formatThematicRuleExpression(
  field: string,
  rule: ThematicClassRule,
  isLast: boolean,
): string {
  const col = field.trim() || 'value';
  if (rule.exactValue !== undefined) {
    return `${col} = '${rule.exactValue}'`;
  }
  const minStr = rule.min !== undefined ? String(rule.min) : '0';
  const maxStr = rule.max !== undefined ? String(rule.max) : '0';
  const op = isLast ? '<=' : '<';
  return `${col} >= ${minStr} AND ${col} ${op} ${maxStr}`;
}

export function formatScaleDenominator(scale: number): string {
  if (!Number.isFinite(scale) || scale <= 0) return '0 (Unbounded)';
  if (scale >= 100_000_000) return '∞';
  return `1:${Math.round(scale).toLocaleString()}`;
}

/* -------------------------------------------------------------------------- */
/* SLD 1.0 / SLD 1.1 & MapLibre Style JSON Generators                         */
/* -------------------------------------------------------------------------- */

function fillPatternWellKnownName(pattern?: FillPatternPreset): string | null {
  switch (pattern) {
    case 'hatch-45':
      return 'shape://slash';
    case 'crosshatch':
      return 'shape://times';
    case 'dots':
      return 'shape://dot';
    case 'grid':
      return 'shape://plus';
    default:
      return null;
  }
}

function dashArrayString(preset: DashPreset): string | null {
  switch (preset) {
    case 'dashed':
      return '8 4';
    case 'dotted':
      return '2 4';
    case 'dashdot':
      return '8 4 2 4';
    default:
      return null;
  }
}

function dashArrayNumbers(preset: DashPreset): number[] | undefined {
  switch (preset) {
    case 'dashed':
      return [4, 2];
    case 'dotted':
      return [1, 2];
    case 'dashdot':
      return [4, 2, 1, 2];
    default:
      return undefined;
  }
}

function xmlEsc(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

export function generateSldXml(
  config: VisualStyleConfig,
  version: 'SLD_10' | 'SLD_11',
  styleName: string,
  thematicField?: string,
  thematicClasses?: ThematicClassRule[],
): string {
  const is11 = version === 'SLD_11';
  const paramTag = is11 ? 'se:SvgParameter' : 'CssParameter';
  const se = is11 ? 'se:' : '';
  const safeName = xmlEsc(styleName || 'studio_style');

  const scaleLines: string[] = [];
  if (config.minScaleDenominator > 0) {
    scaleLines.push(
      `          <${se}MinScaleDenominator>${Math.round(config.minScaleDenominator)}</${se}MinScaleDenominator>`,
    );
  }
  if (config.maxScaleDenominator > 0 && config.maxScaleDenominator < 100_000_000) {
    scaleLines.push(
      `          <${se}MaxScaleDenominator>${Math.round(config.maxScaleDenominator)}</${se}MaxScaleDenominator>`,
    );
  }

  const buildSymbolizers = (overrideColor?: string): string[] => {
    const out: string[] = [];
    const fillHex = overrideColor ?? config.fillColor;
    const strokeHex =
      config.symbolizerKind === 'line' && overrideColor ? overrideColor : config.strokeColor;
    const markHex = overrideColor ?? config.markFillColor;
    const dash = dashArrayString(config.strokeDash);

    if (config.symbolizerKind === 'polygon') {
      const patternWkn = fillPatternWellKnownName(config.fillPattern);
      out.push(`          <${se}PolygonSymbolizer>`);
      if (config.fillEnabled) {
        out.push(`            <${se}Fill>`);
        out.push(`              <${paramTag} name="fill">${fillHex}</${paramTag}>`);
        out.push(`              <${paramTag} name="fill-opacity">${config.fillOpacity.toFixed(2)}</${paramTag}>`);
        out.push(`            </${se}Fill>`);
      }
      if (config.strokeEnabled) {
        out.push(`            <${se}Stroke>`);
        out.push(`              <${paramTag} name="stroke">${strokeHex}</${paramTag}>`);
        out.push(`              <${paramTag} name="stroke-width">${config.strokeWidth}</${paramTag}>`);
        out.push(`              <${paramTag} name="stroke-opacity">${config.strokeOpacity.toFixed(2)}</${paramTag}>`);
        out.push(`              <${paramTag} name="stroke-linecap">${config.strokeLineCap}</${paramTag}>`);
        out.push(`              <${paramTag} name="stroke-linejoin">${config.strokeLineJoin}</${paramTag}>`);
        if (dash) out.push(`              <${paramTag} name="stroke-dasharray">${dash}</${paramTag}>`);
        out.push(`            </${se}Stroke>`);
      }
      out.push(`          </${se}PolygonSymbolizer>`);
      if (config.fillEnabled && patternWkn) {
        const patColor = config.fillPatternColor || strokeHex;
        const patSize = Math.max(4, Math.round(config.fillPatternSize ?? 8));
        out.push(`          <${se}PolygonSymbolizer>`);
        out.push(`            <${se}Fill>`);
        out.push(`              <${se}GraphicFill>`);
        out.push(`                <${se}Graphic>`);
        out.push(`                  <${se}Mark>`);
        out.push(`                    <${se}WellKnownName>${patternWkn}</${se}WellKnownName>`);
        out.push(`                    <${se}Stroke>`);
        out.push(`                      <${paramTag} name="stroke">${patColor}</${paramTag}>`);
        out.push(`                      <${paramTag} name="stroke-width">1</${paramTag}>`);
        out.push(`                    </${se}Stroke>`);
        out.push(`                  </${se}Mark>`);
        out.push(`                  <${se}Size>${patSize}</${se}Size>`);
        out.push(`                </${se}Graphic>`);
        out.push(`              </${se}GraphicFill>`);
        out.push(`            </${se}Fill>`);
        out.push(`          </${se}PolygonSymbolizer>`);
      }
    } else if (config.symbolizerKind === 'line') {
      out.push(`          <${se}LineSymbolizer>`);
      out.push(`            <${se}Stroke>`);
      out.push(`              <${paramTag} name="stroke">${strokeHex}</${paramTag}>`);
      out.push(`              <${paramTag} name="stroke-width">${config.strokeWidth}</${paramTag}>`);
      out.push(`              <${paramTag} name="stroke-opacity">${config.strokeOpacity.toFixed(2)}</${paramTag}>`);
      out.push(`              <${paramTag} name="stroke-linecap">${config.strokeLineCap}</${paramTag}>`);
      out.push(`              <${paramTag} name="stroke-linejoin">${config.strokeLineJoin}</${paramTag}>`);
      if (dash) out.push(`              <${paramTag} name="stroke-dasharray">${dash}</${paramTag}>`);
      out.push(`            </${se}Stroke>`);
      out.push(`          </${se}LineSymbolizer>`);
    } else if (config.symbolizerKind === 'point') {
      out.push(`          <${se}PointSymbolizer>`);
      out.push(`            <${se}Graphic>`);
      out.push(`              <${se}Mark>`);
      out.push(`                <${se}WellKnownName>${config.markShape}</${se}WellKnownName>`);
      out.push(`                <${se}Fill>`);
      out.push(`                  <${paramTag} name="fill">${markHex}</${paramTag}>`);
      out.push(`                  <${paramTag} name="fill-opacity">${config.fillOpacity.toFixed(2)}</${paramTag}>`);
      out.push(`                </${se}Fill>`);
      out.push(`                <${se}Stroke>`);
      out.push(`                  <${paramTag} name="stroke">${config.markStrokeColor}</${paramTag}>`);
      out.push(`                  <${paramTag} name="stroke-width">${config.markStrokeWidth}</${paramTag}>`);
      out.push(`                </${se}Stroke>`);
      out.push(`              </${se}Mark>`);
      out.push(`              <${se}Size>${config.markSize}</${se}Size>`);
      if (config.markRotation !== 0) {
        out.push(`              <${se}Rotation>${config.markRotation}</${se}Rotation>`);
      }
      out.push(`            </${se}Graphic>`);
      out.push(`          </${se}PointSymbolizer>`);
    } else if (config.symbolizerKind === 'raster') {
      out.push(`          <${se}RasterSymbolizer>`);
      out.push(`            <${se}Opacity>${config.rasterOpacity.toFixed(2)}</${se}Opacity>`);
      out.push(`            <${se}ColorMap type="${config.rasterType}">`);
      for (const stop of config.rasterStops) {
        out.push(
          `              <${se}ColorMapEntry color="${stop.color}" quantity="${stop.value}" label="${xmlEsc(stop.label)}" opacity="${stop.opacity.toFixed(2)}" />`,
        );
      }
      out.push(`            </${se}ColorMap>`);
      out.push(`          </${se}RasterSymbolizer>`);
    }

    if (config.labelEnabled && config.labelField.trim() && config.symbolizerKind !== 'raster') {
      out.push(`          <${se}TextSymbolizer>`);
      out.push(`            <${se}Label><ogc:PropertyName>${xmlEsc(config.labelField.trim())}</ogc:PropertyName></${se}Label>`);
      out.push(`            <${se}Font>`);
      out.push(`              <${paramTag} name="font-family">${xmlEsc(config.labelFontFamily)}</${paramTag}>`);
      out.push(`              <${paramTag} name="font-size">${config.labelFontSize}</${paramTag}>`);
      out.push(`            </${se}Font>`);
      out.push(`            <${se}LabelPlacement>`);
      out.push(`              <${se}PointPlacement>`);
      out.push(`                <${se}Displacement><${se}DisplacementX>0</${se}DisplacementX><${se}DisplacementY>${config.labelOffsetY}</${se}DisplacementY></${se}Displacement>`);
      out.push(`              </${se}PointPlacement>`);
      out.push(`            </${se}LabelPlacement>`);
      if (config.haloEnabled) {
        out.push(`            <${se}Halo>`);
        out.push(`              <${se}Radius>${config.haloRadius}</${se}Radius>`);
        out.push(`              <${se}Fill><${paramTag} name="fill">${config.haloColor}</${paramTag}></${se}Fill>`);
        out.push(`            </${se}Halo>`);
      }
      out.push(`            <${se}Fill><${paramTag} name="fill">${config.labelColor}</${paramTag}></${se}Fill>`);
      out.push(`          </${se}TextSymbolizer>`);
    }

    return out;
  };

  const ruleBlocks: string[] = [];
  if (thematicClasses && thematicClasses.length > 0 && thematicField && config.symbolizerKind !== 'raster') {
    const prop = xmlEsc(thematicField);
    thematicClasses.forEach((cls, idx) => {
      const isLast = idx === thematicClasses.length - 1;
      ruleBlocks.push(`        <${se}Rule>`);
      ruleBlocks.push(`          <${se}Name>${xmlEsc(cls.id)}</${se}Name>`);
      ruleBlocks.push(`          <${se}Title>${xmlEsc(cls.label)}</${se}Title>`);
      ruleBlocks.push(`          <ogc:Filter>`);
      if (cls.exactValue !== undefined) {
        ruleBlocks.push(`            <ogc:PropertyIsEqualTo>`);
        ruleBlocks.push(`              <ogc:PropertyName>${prop}</ogc:PropertyName>`);
        ruleBlocks.push(`              <ogc:Literal>${xmlEsc(cls.exactValue)}</ogc:Literal>`);
        ruleBlocks.push(`            </ogc:PropertyIsEqualTo>`);
      } else {
        ruleBlocks.push(`            <ogc:And>`);
        ruleBlocks.push(`              <ogc:PropertyIsGreaterThanOrEqualTo>`);
        ruleBlocks.push(`                <ogc:PropertyName>${prop}</ogc:PropertyName>`);
        ruleBlocks.push(`                <ogc:Literal>${cls.min ?? 0}</ogc:Literal>`);
        ruleBlocks.push(`              </ogc:PropertyIsGreaterThanOrEqualTo>`);
        ruleBlocks.push(`              <ogc:${isLast ? 'PropertyIsLessThanOrEqualTo' : 'PropertyIsLessThan'}>`);
        ruleBlocks.push(`                <ogc:PropertyName>${prop}</ogc:PropertyName>`);
        ruleBlocks.push(`                <ogc:Literal>${cls.max ?? 0}</ogc:Literal>`);
        ruleBlocks.push(`              </ogc:${isLast ? 'PropertyIsLessThanOrEqualTo' : 'PropertyIsLessThan'}>`);
        ruleBlocks.push(`            </ogc:And>`);
      }
      ruleBlocks.push(`          </ogc:Filter>`);
      ruleBlocks.push(...scaleLines);
      ruleBlocks.push(...buildSymbolizers(cls.color));
      ruleBlocks.push(`        </${se}Rule>`);
    });
  } else {
    ruleBlocks.push(`        <${se}Rule>`);
    ruleBlocks.push(`          <${se}Name>default</${se}Name>`);
    ruleBlocks.push(`          <${se}Title>${safeName}</${se}Title>`);
    ruleBlocks.push(...scaleLines);
    ruleBlocks.push(...buildSymbolizers());
    ruleBlocks.push(`        </${se}Rule>`);
  }

  const rootAttrs = is11
    ? 'version="1.1.0" xmlns="http://www.opengis.net/sld" xmlns:se="http://www.opengis.net/se" xmlns:ogc="http://www.opengis.net/ogc"'
    : 'version="1.0.0" xmlns="http://www.opengis.net/sld" xmlns:ogc="http://www.opengis.net/ogc"';

  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    `<StyledLayerDescriptor ${rootAttrs}>`,
    '  <NamedLayer>',
    `    <${se}Name>${safeName}</${se}Name>`,
    '    <UserStyle>',
    `      <${se}Title>${safeName}</${se}Title>`,
    `      <${se}FeatureTypeStyle>`,
    ...ruleBlocks,
    `      </${se}FeatureTypeStyle>`,
    '    </UserStyle>',
    '  </NamedLayer>',
    '</StyledLayerDescriptor>',
  ].join('\n');
}

function ogcScaleToApproxZoom(scaleDenominator: number): number | undefined {
  if (!Number.isFinite(scaleDenominator) || scaleDenominator <= 0) return undefined;
  // Standard OGC 0.28 mm pixel @ Equator, 512px MapLibre tile scale
  const metersPerPixel = scaleDenominator * 0.00028;
  const z = Math.log2(40075016.68557849 / (512 * metersPerPixel));
  return Math.max(0, Math.min(22, Number(z.toFixed(2))));
}

export function generateMapLibreStyleJson(
  config: VisualStyleConfig,
  sourceLayer: string,
  styleName: string,
  thematicField?: string,
  thematicClasses?: ThematicClassRule[],
): string {
  const minzoom =
    config.maxScaleDenominator > 0 && config.maxScaleDenominator < 100_000_000
      ? ogcScaleToApproxZoom(config.maxScaleDenominator)
      : undefined;
  const maxzoom =
    config.minScaleDenominator > 0
      ? ogcScaleToApproxZoom(config.minScaleDenominator)
      : undefined;

  let colorExpr: unknown =
    config.symbolizerKind === 'line'
      ? config.strokeColor
      : config.symbolizerKind === 'point'
        ? config.markFillColor
        : config.fillColor;

  if (thematicClasses && thematicClasses.length > 0 && thematicField) {
    const isUnique = thematicClasses.some((c) => c.exactValue !== undefined);
    if (isUnique) {
      const matchArgs: unknown[] = ['match', ['to-string', ['get', thematicField]]];
      for (const cls of thematicClasses) {
        if (cls.exactValue !== undefined) {
          matchArgs.push(cls.exactValue, cls.color);
        }
      }
      matchArgs.push(config.fillColor);
      colorExpr = matchArgs;
    } else {
      const stepArgs: unknown[] = ['step', ['to-number', ['get', thematicField]], thematicClasses[0]?.color ?? config.fillColor];
      for (let i = 1; i < thematicClasses.length; i += 1) {
        const cls = thematicClasses[i];
        if (cls) {
          stepArgs.push(cls.min ?? 0, cls.color);
        }
      }
      colorExpr = stepArgs;
    }
  }

  const layers: Record<string, unknown>[] = [];
  const zoomBounds = {
    ...(minzoom !== undefined ? { minzoom } : {}),
    ...(maxzoom !== undefined ? { maxzoom } : {}),
  };

  const layerSlug = sourceLayer || 'default_layer';

  if (config.symbolizerKind === 'polygon') {
    if (config.fillEnabled) {
      layers.push({
        id: `${layerSlug}-fill`,
        type: 'fill',
        source: 'geoserver-mvt',
        'source-layer': layerSlug,
        ...zoomBounds,
        paint: {
          'fill-color': colorExpr,
          'fill-opacity': Number(config.fillOpacity.toFixed(2)),
        },
      });
    }
    if (config.strokeEnabled) {
      const dash = dashArrayNumbers(config.strokeDash);
      layers.push({
        id: `${layerSlug}-outline`,
        type: 'line',
        source: 'geoserver-mvt',
        'source-layer': layerSlug,
        ...zoomBounds,
        layout: {
          'line-cap': config.strokeLineCap,
          'line-join': config.strokeLineJoin,
        },
        paint: {
          'line-color': config.strokeColor,
          'line-width': config.strokeWidth,
          'line-opacity': Number(config.strokeOpacity.toFixed(2)),
          ...(dash ? { 'line-dasharray': dash } : {}),
        },
      });
    }
  } else if (config.symbolizerKind === 'line') {
    const dash = dashArrayNumbers(config.strokeDash);
    layers.push({
      id: `${layerSlug}-line`,
      type: 'line',
      source: 'geoserver-mvt',
      'source-layer': layerSlug,
      ...zoomBounds,
      layout: {
        'line-cap': config.strokeLineCap,
        'line-join': config.strokeLineJoin,
      },
      paint: {
        'line-color': colorExpr,
        'line-width': config.strokeWidth,
        'line-opacity': Number(config.strokeOpacity.toFixed(2)),
        ...(dash ? { 'line-dasharray': dash } : {}),
      },
    });
  } else if (config.symbolizerKind === 'point') {
    layers.push({
      id: `${layerSlug}-points`,
      type: 'circle',
      source: 'geoserver-mvt',
      'source-layer': layerSlug,
      ...zoomBounds,
      paint: {
        'circle-radius': Math.max(1, config.markSize / 2),
        'circle-color': colorExpr,
        'circle-opacity': Number(config.fillOpacity.toFixed(2)),
        'circle-stroke-color': config.markStrokeColor,
        'circle-stroke-width': config.markStrokeWidth,
      },
    });
  } else if (config.symbolizerKind === 'raster') {
    layers.push({
      id: `${layerSlug}-raster`,
      type: 'raster',
      source: 'geoserver-wms',
      ...zoomBounds,
      paint: {
        'raster-opacity': Number(config.rasterOpacity.toFixed(2)),
      },
    });
  }

  if (config.labelEnabled && config.labelField.trim() && config.symbolizerKind !== 'raster') {
    layers.push({
      id: `${layerSlug}-labels`,
      type: 'symbol',
      source: 'geoserver-mvt',
      'source-layer': layerSlug,
      ...zoomBounds,
      layout: {
        'text-field': ['get', config.labelField.trim()],
        'text-size': config.labelFontSize,
        'text-font': [config.labelFontFamily],
        'text-offset': [0, Number((config.labelOffsetY / 10).toFixed(2))],
      },
      paint: {
        'text-color': config.labelColor,
        ...(config.haloEnabled
          ? {
              'text-halo-color': config.haloColor,
              'text-halo-width': config.haloRadius,
            }
          : {}),
      },
    });
  }

  return JSON.stringify(
    {
      version: 8,
      name: styleName || 'studio_style',
      sources: {},
      layers,
    },
    null,
    2,
  );
}

/* -------------------------------------------------------------------------- */
/* Best-Effort Visual Hints Parser & Client-Side Fallback Conversion Analyzer */
/* -------------------------------------------------------------------------- */

export function parseVisualHintsFromContent(
  rawContent: string,
  format: StyleFormat,
): Partial<VisualStyleConfig> {
  const hints: Partial<VisualStyleConfig> = {};
  if (!rawContent.trim()) return hints;

  if (format === 'MAPLIBRE_JSON') {
    try {
      const doc = JSON.parse(rawContent) as { layers?: Array<Record<string, unknown>> };
      const layers = Array.isArray(doc.layers) ? doc.layers : [];
      for (const lyr of layers) {
        const type = lyr.type;
        const paint = (lyr.paint ?? {}) as Record<string, unknown>;
        const layout = (lyr.layout ?? {}) as Record<string, unknown>;
        if (type === 'fill') {
          hints.symbolizerKind = 'polygon';
          if (typeof paint['fill-color'] === 'string') hints.fillColor = paint['fill-color'];
          if (typeof paint['fill-opacity'] === 'number') hints.fillOpacity = paint['fill-opacity'];
        } else if (type === 'line') {
          if (!hints.symbolizerKind) hints.symbolizerKind = 'line';
          if (typeof paint['line-color'] === 'string') hints.strokeColor = paint['line-color'];
          if (typeof paint['line-width'] === 'number') hints.strokeWidth = paint['line-width'];
          if (typeof paint['line-opacity'] === 'number') hints.strokeOpacity = paint['line-opacity'];
        } else if (type === 'circle') {
          hints.symbolizerKind = 'point';
          if (typeof paint['circle-color'] === 'string') hints.markFillColor = paint['circle-color'];
          if (typeof paint['circle-radius'] === 'number') hints.markSize = paint['circle-radius'] * 2;
          if (typeof paint['circle-stroke-color'] === 'string') hints.markStrokeColor = paint['circle-stroke-color'];
        } else if (type === 'raster') {
          hints.symbolizerKind = 'raster';
          if (typeof paint['raster-opacity'] === 'number') hints.rasterOpacity = paint['raster-opacity'];
        } else if (type === 'symbol') {
          hints.labelEnabled = true;
          if (typeof paint['text-color'] === 'string') hints.labelColor = paint['text-color'];
          if (typeof layout['text-size'] === 'number') hints.labelFontSize = layout['text-size'];
          if (typeof paint['text-halo-color'] === 'string') {
            hints.haloEnabled = true;
            hints.haloColor = paint['text-halo-color'];
          }
          if (typeof paint['text-halo-width'] === 'number') hints.haloRadius = paint['text-halo-width'];
        }
      }
    } catch {
      // keep defaults when JSON is partially edited
    }
    return hints;
  }

  // SLD XML quick heuristic extraction
  if (rawContent.includes('RasterSymbolizer')) hints.symbolizerKind = 'raster';
  else if (rawContent.includes('PointSymbolizer') && !rawContent.includes('PolygonSymbolizer'))
    hints.symbolizerKind = 'point';
  else if (rawContent.includes('LineSymbolizer') && !rawContent.includes('PolygonSymbolizer'))
    hints.symbolizerKind = 'line';
  else if (rawContent.includes('PolygonSymbolizer')) hints.symbolizerKind = 'polygon';

  const fillMatch = rawContent.match(/name="fill"[^>]*>\s*(#[0-9a-fA-F]{3,8})\s*</);
  if (fillMatch?.[1]) hints.fillColor = fillMatch[1];
  const fillOpMatch = rawContent.match(/name="fill-opacity"[^>]*>\s*([0-9.]+)\s*</);
  if (fillOpMatch?.[1] && Number.isFinite(Number(fillOpMatch[1]))) {
    hints.fillOpacity = Number(fillOpMatch[1]);
  }
  const strokeMatch = rawContent.match(/name="stroke"[^>]*>\s*(#[0-9a-fA-F]{3,8})\s*</);
  if (strokeMatch?.[1]) hints.strokeColor = strokeMatch[1];
  const strokeWMatch = rawContent.match(/name="stroke-width"[^>]*>\s*([0-9.]+)\s*</);
  if (strokeWMatch?.[1] && Number.isFinite(Number(strokeWMatch[1]))) {
    hints.strokeWidth = Number(strokeWMatch[1]);
  }

  if (rawContent.includes('GraphicFill')) {
    if (rawContent.includes('shape://times')) hints.fillPattern = 'crosshatch';
    else if (rawContent.includes('shape://dot')) hints.fillPattern = 'dots';
    else if (rawContent.includes('shape://plus')) hints.fillPattern = 'grid';
    else if (rawContent.includes('shape://slash')) hints.fillPattern = 'hatch-45';
  } else {
    hints.fillPattern = 'none';
  }

  const dashMatch = rawContent.match(/name="stroke-dasharray"[^>]*>\s*([0-9.\s]+)\s*</);
  if (dashMatch?.[1]) {
    const trimmed = dashMatch[1].trim();
    if (trimmed.startsWith('2 ')) hints.strokeDash = 'dotted';
    else if (trimmed.split(/\s+/).length >= 4) hints.strokeDash = 'dashdot';
    else hints.strokeDash = 'dashed';
  }

  const minScaleMatch = rawContent.match(/MinScaleDenominator>\s*([0-9.]+)\s*</);
  if (minScaleMatch?.[1] && Number.isFinite(Number(minScaleMatch[1]))) {
    hints.minScaleDenominator = Number(minScaleMatch[1]);
  }
  const maxScaleMatch = rawContent.match(/MaxScaleDenominator>\s*([0-9.]+)\s*</);
  if (maxScaleMatch?.[1] && Number.isFinite(Number(maxScaleMatch[1]))) {
    hints.maxScaleDenominator = Number(maxScaleMatch[1]);
  }

  if (rawContent.includes('TextSymbolizer')) {
    hints.labelEnabled = true;
    const labelPropMatch = rawContent.match(/Label>\s*<[^>]*PropertyName>\s*([^<]+?)\s*</);
    if (labelPropMatch?.[1]) hints.labelField = labelPropMatch[1];
    if (rawContent.includes('Halo')) hints.haloEnabled = true;
  }

  return hints;
}

/**
 * Local fallback converter & explicit lossy-element reporter when the backend
 * `/api/v1/styles/convert` endpoint is offline or returns an error.
 */
export function buildFallbackConversionReport(
  sourceFormat: StyleFormat,
  targetFormat: StyleFormat,
  rawContent: string,
  currentConfig: VisualStyleConfig,
  styleName: string,
  previewLayer: string,
): StyleConversionReport {
  const issues: ConversionIssue[] = [];
  const hints = parseVisualHintsFromContent(rawContent, sourceFormat);
  const merged: VisualStyleConfig = { ...currentConfig, ...hints };

  if (sourceFormat !== 'MAPLIBRE_JSON' && targetFormat === 'MAPLIBRE_JSON') {
    if (rawContent.includes('RasterSymbolizer') || rawContent.includes('ColorMap')) {
      issues.push({
        severity: 'lost',
        element: 'sld:RasterSymbolizer / ColorMap',
        message: 'MapLibre GL raster layers cannot express SLD ColorMap band ramp classification client-side.',
        suggestion: 'Keep Authoritative Server WMS preview enabled for accurate raster rendering.',
      });
    }
    if (rawContent.includes('GraphicFill') || rawContent.includes('GraphicStroke')) {
      issues.push({
        severity: 'approximated',
        element: 'sld:GraphicFill / GraphicStroke',
        message: 'Vector hatch/pattern fills require a pre-packed sprite sheet in MapLibre GL.',
        suggestion: 'Upload SVG icon assets in Resources Manager and bind via sprite ID.',
      });
    }
    if (rawContent.includes('MinScaleDenominator') || rawContent.includes('MaxScaleDenominator')) {
      issues.push({
        severity: 'approximated',
        element: 'sld:MinScaleDenominator / MaxScaleDenominator',
        message: 'OGC 0.28 mm scale denominators were converted to approximate Web Mercator zoom levels at the equator.',
        suggestion: 'Verify scale cutoffs on Server WMS preview at target latitude.',
      });
    }
    if (rawContent.includes('VendorOption')) {
      issues.push({
        severity: 'lost',
        element: 'sld:VendorOption',
        message: 'GeoServer-specific VendorOption directives have no 1:1 MapLibre equivalent and were dropped.',
      });
    }
  } else if (sourceFormat === 'MAPLIBRE_JSON' && targetFormat !== 'MAPLIBRE_JSON') {
    if (rawContent.includes('fill-extrusion')) {
      issues.push({
        severity: 'lost',
        element: 'fill-extrusion (2.5D height)',
        message: 'SLD 1.0/1.1 is strictly 2D and does not support 3D building extrusion heights.',
        suggestion: 'Downgraded to 2D PolygonSymbolizer fill in SLD output.',
      });
    }
    if (rawContent.includes('"interpolate"') || rawContent.includes('"zoom"')) {
      issues.push({
        severity: 'approximated',
        element: 'MapLibre zoom interpolate expression',
        message: 'Continuous zoom-based paint interpolation was approximated using discrete SLD scale rules.',
      });
    }
    if (rawContent.includes('text-halo-blur')) {
      issues.push({
        severity: 'lost',
        element: 'text-halo-blur',
        message: 'SLD Halo supports crisp radius only; Gaussian halo blur is not represented in SLD.',
      });
    }
  } else if (sourceFormat !== targetFormat) {
    issues.push({
      severity: 'info',
      element: `${sourceFormat} → ${targetFormat}`,
      message: 'Mapped CssParameter ↔ se:SvgParameter and Symbology Encoding namespace prefixes.',
    });
  }

  const output_content =
    targetFormat === 'MAPLIBRE_JSON'
      ? generateMapLibreStyleJson(merged, previewLayer, styleName)
      : generateSldXml(merged, targetFormat, styleName);

  return {
    source_format: sourceFormat,
    target_format: targetFormat,
    output_content,
    lossy: issues.some((i) => i.severity === 'lost' || i.severity === 'approximated'),
    issues,
  };
}
