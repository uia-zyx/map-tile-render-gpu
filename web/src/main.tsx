import {createRoot} from 'react-dom/client';
import 'ol/ol.css';
import './styles.css';
import {App} from './App';
import {LandingPage} from './LandingPage';
createRoot(document.getElementById('root')!).render(location.pathname==='/'&&!new URLSearchParams(location.search).has('project')?<LandingPage/>:<App/>);
