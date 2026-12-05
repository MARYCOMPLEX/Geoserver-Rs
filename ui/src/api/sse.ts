import { useEffect, useRef, useState } from 'react';
import { useInstanceStore } from '@/store/instanceStore';
import type { CatalogSseEvent, LiveRequestEvent, LogEntry } from './types';

export type SseConnectionStatus = 'idle' | 'connecting' | 'open' | 'reconnecting' | 'error';

export interface UseEventStreamOptions<T> {
  enabled?: boolean;
  onMessage?: (data: T, eventType: string, id?: string) => void;
  onError?: (error: Error) => void;
  /** Maximum exponential backoff delay in ms (default 15000). */
  maxReconnectDelayMs?: number;
}

/**
 * Fetch-based SSE client hook.
 *
 * Uses fetch() + ReadableStream instead of browser EventSource so that
 * Authorization / X-API-Key headers can be sent securely without ever
 * leaking tokens into URL query strings (Review B3 / R14 / AUTH-13).
 * Automatically reconnects on network glitches and re-binds whenever
 * activeInstanceId or localSession (port/token) changes (DSK-32).
 */
export function useEventStream<T = unknown>(
  path: string,
  options: UseEventStreamOptions<T> = {},
): { status: SseConnectionStatus; lastEventId: string | null } {
  const { enabled = true, maxReconnectDelayMs = 15000 } = options;
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const localSessionPort = useInstanceStore((s) => s.localSession?.port);
  const localSessionToken = useInstanceStore((s) => s.localSession?.token);
  const activeToken = useInstanceStore((s) => s.tokensByInstance[s.activeInstanceId]);

  const [status, setStatus] = useState<SseConnectionStatus>('idle');
  const lastEventIdRef = useRef<string | null>(null);
  const [lastEventId, setLastEventId] = useState<string | null>(null);

  const onMessageRef = useRef(options.onMessage);
  onMessageRef.current = options.onMessage;
  const onErrorRef = useRef(options.onError);
  onErrorRef.current = options.onError;

  useEffect(() => {
    if (!enabled) {
      setStatus('idle');
      return;
    }

    let cancelled = false;
    let attempt = 0;
    let currentAbort: AbortController | null = null;
    let retryTimer: number | null = null;

    const connect = async () => {
      if (cancelled) return;
      const target = useInstanceStore.getState().getActiveTarget();
      const baseUrl = target.baseUrl.replace(/\/+$/, '');
      const normalizedPath = path.startsWith('/') ? path : `/${path}`;
      const url = `${baseUrl}${normalizedPath}`;

      const headers = new Headers({
        Accept: 'text/event-stream',
        'Cache-Control': 'no-cache',
      });

      if (target.token) {
        if (target.authKind === 'api_key') {
          headers.set('X-API-Key', target.token);
        } else if (target.authKind === 'basic') {
          headers.set(
            'Authorization',
            target.token.startsWith('Basic ') ? target.token : `Basic ${target.token}`,
          );
        } else {
          headers.set(
            'Authorization',
            target.token.startsWith('Bearer ') ? target.token : `Bearer ${target.token}`,
          );
        }
      }
      if (lastEventIdRef.current) {
        headers.set('Last-Event-ID', lastEventIdRef.current);
      }

      currentAbort = new AbortController();
      setStatus(attempt === 0 ? 'connecting' : 'reconnecting');

      try {
        const response = await fetch(url, {
          method: 'GET',
          headers,
          signal: currentAbort.signal,
          credentials: baseUrl === '' ? 'same-origin' : 'omit',
        });

        if (!response.ok || !response.body) {
          throw new Error(`SSE HTTP ${response.status}`);
        }

        attempt = 0;
        setStatus('open');

        const reader = response.body.getReader();
        const decoder = new TextDecoder();
        let buffer = '';
        let eventName = 'message';
        let dataLines: string[] = [];
        let eventId: string | undefined;

        const dispatch = () => {
          if (dataLines.length === 0) return;
          const raw = dataLines.join('\n');
          dataLines = [];
          const currentType = eventName;
          eventName = 'message';
          if (eventId) {
            lastEventIdRef.current = eventId;
            setLastEventId(eventId);
          }
          try {
            const parsed = JSON.parse(raw) as T;
            onMessageRef.current?.(parsed, currentType, eventId);
          } catch {
            onMessageRef.current?.(raw as unknown as T, currentType, eventId);
          }
        };

        while (!cancelled) {
          const { done, value } = await reader.read();
          if (done) break;
          buffer += decoder.decode(value, { stream: true });
          const lines = buffer.split(/\r?\n/);
          buffer = lines.pop() ?? '';

          for (const line of lines) {
            if (line === '') {
              dispatch();
            } else if (line.startsWith(':')) {
              // SSE comment / heartbeat
            } else if (line.startsWith('event:')) {
              eventName = line.slice(6).trim() || 'message';
            } else if (line.startsWith('id:')) {
              eventId = line.slice(3).trim();
            } else if (line.startsWith('data:')) {
              dataLines.push(line.slice(5).trimStart());
            }
          }
        }
      } catch (err) {
        if (cancelled || (err as Error)?.name === 'AbortError') return;
        setStatus('error');
        onErrorRef.current?.(err instanceof Error ? err : new Error(String(err)));
      }

      if (!cancelled) {
        attempt += 1;
        const delay = Math.min(maxReconnectDelayMs, 1000 * Math.pow(1.8, Math.min(attempt, 6)));
        setStatus('reconnecting');
        retryTimer = window.setTimeout(() => {
          void connect();
        }, delay);
      }
    };

    void connect();

    return () => {
      cancelled = true;
      currentAbort?.abort();
      if (retryTimer !== null) {
        window.clearTimeout(retryTimer);
      }
    };
  }, [path, enabled, maxReconnectDelayMs, activeInstanceId, localSessionPort, localSessionToken, activeToken]);

  return { status, lastEventId };
}

export function useCatalogEventStream(
  onEvent: (event: CatalogSseEvent) => void,
  enabled = true,
) {
  return useEventStream<CatalogSseEvent>('/api/v1/events/catalog', {
    enabled,
    onMessage: (data) => onEvent(data),
  });
}

export function useLiveRequestStream(
  onEvent: (event: LiveRequestEvent) => void,
  enabled = true,
) {
  return useEventStream<LiveRequestEvent>('/api/v1/observability/live-stream', {
    enabled,
    onMessage: (data) => onEvent(data),
  });
}

export function useLiveLogStream(onEntry: (entry: LogEntry) => void, enabled = true) {
  return useEventStream<LogEntry>('/api/v1/observability/logs/stream', {
    enabled,
    onMessage: (data) => onEntry(data),
  });
}
