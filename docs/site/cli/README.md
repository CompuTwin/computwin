# CompuTwin CLI guide

The [home page](docs/index.md) links to a board example, the coding agent
guide and the setup instructions. Edit the pages in the docs directory
and the navigation in mkdocs.yml.

Run these commands from the repository root to build or preview the guide.

~~~sh
python3 -m venv /tmp/ct-guide-env
. /tmp/ct-guide-env/bin/activate
python3 -m pip install -r docs/site/cli/requirements.txt
make guide
python3 -m mkdocs serve -f docs/site/cli/mkdocs.yml
~~~

Only the built HTML and its supporting files belong on GitHub Pages.
