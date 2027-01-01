const React = require('react');
const { Form, ActionPanel, Action, environment } = require('@vicinae/api');

const send = (values) =>
  require('node:fs').writeFileSync(environment.supportPath + '/submitted.json', JSON.stringify(values));

module.exports.default = () =>
  React.createElement(
    Form,
    {
      actions: React.createElement(
        ActionPanel,
        null,
        React.createElement(Action.SubmitForm, { title: 'Send', onSubmit: send }),
      ),
    },
    React.createElement(Form.TextField, { id: 'who', title: 'Who to greet' }),
    React.createElement(Form.Checkbox, { id: 'loud', label: 'Shout it' }),
  );
