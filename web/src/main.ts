import { mount } from 'svelte';
import App from './App.svelte';
import './app.css';

mount(App, { target: document.getElementById('app')! });

// Installable app + image cache. Browsers only allow service workers on HTTPS (or
// localhost); see the README for HTTPS on your phone via Tailscale Serve.
if ('serviceWorker' in navigator && window.isSecureContext) {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch((e) => console.warn('service worker not registered:', e));
  });
}
