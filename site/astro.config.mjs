import { defineConfig } from 'astro/config';
import solidJs from '@astrojs/solid-js';
import sitemap from '@astrojs/sitemap';

export default defineConfig({
  site: process.env.SITE_URL || 'https://rlit.gamesci-lite.com',
  output: 'static',
  trailingSlash: 'always',
  compressHTML: true,
  i18n: {
    defaultLocale: 'en',
    locales: ['en', 'zh'],
    routing: {
      prefixDefaultLocale: false,
    },
  },
  integrations: [
    solidJs(),
    sitemap({
      i18n: {
        defaultLocale: 'en',
        locales: {
          en: 'en-US',
          zh: 'zh-Hans',
        },
      },
    }),
  ],
  build: {
    inlineStylesheets: 'auto',
  },
  vite: {
    plugins: [
      {
        name: 'utf8-txt-charset',
        configureServer(server) {
          server.middlewares.use((req, res, next) => {
            if (req.url && /\.txt(\?|$)/.test(req.url)) {
              res.setHeader('Content-Type', 'text/plain; charset=utf-8');
            }
            next();
          });
        },
        configurePreviewServer(server) {
          server.middlewares.use((req, res, next) => {
            if (req.url && /\.txt(\?|$)/.test(req.url)) {
              res.setHeader('Content-Type', 'text/plain; charset=utf-8');
            }
            next();
          });
        },
      },
    ],
  },
});
