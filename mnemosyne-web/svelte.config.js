import adapter from '@sveltejs/adapter-static';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

/**
 * A static single-page app. The Mnemosyne server embeds the build and adds what is only known
 * at run time: the settings in `/_app/env.js`, the Content-Security-Policy and the other
 * security headers (see `mnemosyne-server/crates/server/src/web.rs`).
 *
 * @type {import('@sveltejs/kit').Config}
 */
const config = {
  preprocess: vitePreprocess(),
  kit: {
    adapter: adapter({ fallback: 'index.html' })
  }
};

export default config;
