import React, { createContext, useContext, useMemo } from 'react';
import { getPlatformAdapter, type PlatformAdapter } from './adapter';

export * from './adapter';

const PlatformContext = createContext<PlatformAdapter | null>(null);

export interface PlatformProviderProps {
  adapter?: PlatformAdapter;
  children: React.ReactNode;
}

export function PlatformProvider({ adapter, children }: PlatformProviderProps) {
  const value = useMemo(() => adapter ?? getPlatformAdapter(), [adapter]);
  return <PlatformContext.Provider value={value}>{children}</PlatformContext.Provider>;
}

export function usePlatform(): PlatformAdapter {
  const ctx = useContext(PlatformContext);
  return ctx ?? getPlatformAdapter();
}
