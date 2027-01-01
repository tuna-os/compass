const { environment } = require('@vicinae/api');

module.exports.default = async (props) => {
  require('node:fs').writeFileSync(environment.supportPath + '/greeted.txt', 'hi ' + props.arguments.name);
};
