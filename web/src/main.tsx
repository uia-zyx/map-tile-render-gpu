import {createRoot} from 'react-dom/client';
import 'ol/ol.css';
import './styles/global.css';
import './styles/dataWorkspace.css';
import {App} from './app/App';
import {StudioErrorBoundary} from './components/layout/StudioErrorBoundary';
import {safeUiFailure} from './domain/ui/uiFailureDomain';
createRoot(document.getElementById('root')!,{onCaughtError:(error,info)=>console.error('[RustMap] UI failure',safeUiFailure(error,info.componentStack))}).render(<StudioErrorBoundary><App/></StudioErrorBoundary>);
