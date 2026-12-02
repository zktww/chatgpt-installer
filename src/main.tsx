import { createRoot } from 'react-dom/client';
import { App } from './App';
import { connectBackend } from './backend';
import { Installer } from './installer';
import './styles.css';

const installer = new Installer(await connectBackend());
const root = document.getElementById('root');

if (root) createRoot(root).render(<App installer={installer} />);
void installer.start();
