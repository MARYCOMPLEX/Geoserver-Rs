import { create } from 'zustand';

export type ToastVariant = 'info' | 'success' | 'warning' | 'error';

export interface ToastItem {
  id: string;
  variant: ToastVariant;
  title: string;
  description?: string;
  code?: string;
  requestId?: string;
  durationMs?: number;
  createdAt: number;
}

interface ToastState {
  toasts: ToastItem[];
  push: (input: Omit<ToastItem, 'id' | 'createdAt'>) => string;
  dismiss: (id: string) => void;
  clear: () => void;
}

let toastSeq = 0;

export const useToastStore = create<ToastState>((set, get) => ({
  toasts: [],
  push: (input) => {
    const existing = get().toasts.find(
      (t) =>
        t.variant === input.variant &&
        ((input.code && t.code === input.code && t.title === input.title) ||
          (t.title === input.title && t.description === input.description)),
    );
    if (existing) {
      return existing.id;
    }

    const id = `toast-${Date.now()}-${++toastSeq}`;
    const item: ToastItem = {
      ...input,
      id,
      createdAt: Date.now(),
      durationMs: input.durationMs ?? (input.variant === 'error' ? 7000 : 4200),
    };
    set((state) => ({
      toasts: [...state.toasts.slice(-3), item],
    }));

    if (item.durationMs && item.durationMs > 0) {
      window.setTimeout(() => {
        if (get().toasts.some((t) => t.id === id)) {
          get().dismiss(id);
        }
      }, item.durationMs);
    }

    return id;
  },
  dismiss: (id) =>
    set((state) => ({
      toasts: state.toasts.filter((t) => t.id !== id),
    })),
  clear: () => set({ toasts: [] }),
}));

export const toast = {
  info: (title: string, description?: string) =>
    useToastStore.getState().push({ variant: 'info', title, description }),
  success: (title: string, description?: string) =>
    useToastStore.getState().push({ variant: 'success', title, description }),
  warning: (title: string, description?: string) =>
    useToastStore.getState().push({ variant: 'warning', title, description }),
  error: (title: string, description?: string, meta?: { code?: string; requestId?: string }) =>
    useToastStore.getState().push({
      variant: 'error',
      title,
      description,
      code: meta?.code,
      requestId: meta?.requestId,
    }),
};
