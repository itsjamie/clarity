import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { App } from '@/app/app';
import { AppProvider } from '@/app/provider';
import { sweepPresenterCredentials } from '@/lib/storage/session-storage';
import '@/styles/index.css';

try {
  sweepPresenterCredentials();
} catch {
  // Storage may be disabled by the browser. Still render the landing page.
}
const root = document.getElementById('root');
if (!root) throw new Error('Application root element is missing.');

createRoot(root).render(
  <StrictMode>
    <AppProvider>
      <App />
    </AppProvider>
  </StrictMode>,
);
