import {createRoot} from 'react-dom/client';
import 'ol/ol.css';
import './styles.css';
import './dataWorkspace.css';
import {App} from './App';
import {StudioErrorBoundary} from './components/StudioErrorBoundary';
import {safeUiFailure} from './uiFailureDomain';
createRoot(document.getElementById('root')!,{onCaughtError:(error,info)=>console.error('[RustMap] UI failure',safeUiFailure(error,info.componentStack))}).render(<StudioErrorBoundary><App/></StudioErrorBoundary>);
