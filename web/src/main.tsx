import {createRoot} from 'react-dom/client';
import './styles/global.css';
import './styles/dataWorkspace.css';
import {App} from './app/App';
import {StudioErrorBoundary} from './components/layout/StudioErrorBoundary';
import {safeUiFailure} from './domain/ui/uiFailureDomain';
import {watchLegacyAIKey} from './domain/ai/credentialStorage';
watchLegacyAIKey();
createRoot(document.getElementById('root')!,{onCaughtError:(error,info)=>console.error('[RustMap] UI failure',safeUiFailure(error,info.componentStack))}).render(<StudioErrorBoundary><App/></StudioErrorBoundary>);
