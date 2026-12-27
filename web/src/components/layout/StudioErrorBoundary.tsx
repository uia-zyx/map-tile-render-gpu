import {Component,type ReactNode} from 'react';
import {translate as t} from '../../i18n';
export class StudioErrorBoundary extends Component<{children:ReactNode},{failed:boolean}>{
 state={failed:false};
 static getDerivedStateFromError(){return {failed:true};}
 render(){if(!this.state.failed)return this.props.children;
  return <main className="empty-panel" role="alert" style={{height:'100%',alignContent:'center',padding:24}}><h2>{t('Интерфейс остановлен из-за ошибки')}</h2><p>{t('Несохранённые изменения могут быть потеряны.')}</p><button className="primary" onClick={()=>location.reload()}>{t('Перезагрузить страницу')}</button></main>;
 }
}
