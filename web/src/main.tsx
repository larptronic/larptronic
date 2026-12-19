import { createRoot } from 'react-dom/client';
import { App } from './App';
import { applyTheme, loadCustomTheme, loadThemePref, resolveTheme } from './theme';
import './index.css';

// Apply the saved theme before the first paint so there is no flash of the wrong palette.
const pref = loadThemePref();
applyTheme(resolveTheme(pref.choice, loadCustomTheme(), window.matchMedia('(prefers-color-scheme: dark)').matches), pref.accent);

createRoot(document.getElementById('root')!).render(<App />);
