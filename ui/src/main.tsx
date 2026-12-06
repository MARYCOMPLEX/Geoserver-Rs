import React from 'react';
import ReactDOM from 'react-dom/client';
import '@fontsource-variable/inter/standard.css';
import '@fontsource-variable/inter/standard-italic.css';
import '@fontsource-variable/noto-sans-sc';
import '@fontsource-variable/jetbrains-mono';
import '@fontsource-variable/jetbrains-mono/wght-italic.css';
import { ensureLocaleLoaded } from '@/i18n';
import { useWorkbenchStore } from '@/store/workbenchStore';
import '@/styles/index.css';
import { App } from './App';

void (async () => {
  try {
    await ensureLocaleLoaded(useWorkbenchStore.getState().locale);
  } catch (err) {
    console.warn('[i18n] Initial locale preload failed, continuing with fallback:', err);
  }

  ReactDOM.createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
})();
