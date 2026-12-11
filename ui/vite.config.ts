import { defineConfig } from 'vite';

export default defineConfig({
  server: { fs: { allow: ['.', '../assets/skins', '../demo/build-editor'] } },
  build: { rolldownOptions: { input: ['index.html', 'wardrobe.html', 'editor.html', 'update.html'] } },
});
