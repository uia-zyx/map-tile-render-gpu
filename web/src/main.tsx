import {createRoot} from 'react-dom/client';
import 'ol/ol.css';
import './styles.css';
import './dataWorkspace.css';
import {App} from './App';
createRoot(document.getElementById('root')!).render(<App/>);
