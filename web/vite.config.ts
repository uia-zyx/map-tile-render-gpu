import tailwindcss from '@tailwindcss/vite';
import {fileURLToPath,URL} from 'node:url';
import {defineConfig,loadEnv} from 'vite';
import react from '@vitejs/plugin-react';
export default defineConfig(({mode})=>{
 const target=loadEnv(mode,'.','').MAP_API_URL||'http://127.0.0.1:8080';
 return {plugins:[react(),tailwindcss()],resolve:{alias:{'@':fileURLToPath(new URL('./src',import.meta.url))}},base:'/',server:{proxy:Object.fromEntries(['/layers','/healthz','/tiles','/tiles3d','/scene3d','/wms','/exports','/ai','/api','/docs','/terrain','/legend','/tilejson','/composite','/builtin-symbols','/search'].map(path=>[path,{target,changeOrigin:false}]))},build:{outDir:'dist',reportCompressedSize:false,rollupOptions:{output:{manualChunks(id){if(id.includes('/node_modules/ol/'))return 'openlayers';if(id.includes('/node_modules/react/')||id.includes('/node_modules/react-dom/')||id.includes('/node_modules/scheduler/'))return 'react';}}}}};
});
