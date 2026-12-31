// The sample extension for .github/scripts/fork-e2e.sh: one list, one action.
const React = require('react');
const { List, ActionPanel, Action } = require('@vicinae/api');

const act = () => require('node:fs').writeFileSync(__dirname + '/acted.txt', 'acted');

module.exports.default = () =>
  React.createElement(
    List,
    { navigationTitle: 'Greetings' },
    React.createElement(List.Item, {
      title: 'hello from the extension',
      actions: React.createElement(ActionPanel, null, React.createElement(Action, { title: 'Act', onAction: act })),
    }),
  );
