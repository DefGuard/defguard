import { createFormHook } from '@tanstack/react-form';
import { FormPemUploadField } from './components/FormPemUploadField/FormPemUploadField';
import { FormSecretInput } from './components/FormSecretInput/FormSecretInput';
import { FormSelectMultiple } from './components/FormSelectMultiple/FormSelectMultiple';
import { FormUploadField } from './components/FormUploadField/FormUploadField';
import { FormCheckbox } from './defguard-ui/components/form/FormCheckbox/FormCheckbox';
import { FormCheckboxGroup } from './defguard-ui/components/form/FormCheckboxGroup/FormCheckboxGroup';
import { FormChipInput } from './defguard-ui/components/form/FormChipInput/FormChipInput';
import { FormDateInput } from './defguard-ui/components/form/FormDateInput/FormDateInput';
import { FormInput } from './defguard-ui/components/form/FormInput/FormInput';
import { FormInteractiveBlock } from './defguard-ui/components/form/FormInteractiveBlock/FormInteractiveBlock';
import { FormMultiSelect } from './defguard-ui/components/form/FormMultiSelect/FormMultiSelect';
import { FormRadio } from './defguard-ui/components/form/FormRadio/FormRadio';
import { FormSelect } from './defguard-ui/components/form/FormSelect/FormSelect';
import { FormSubmitButton } from './defguard-ui/components/form/FormSubmitButton/FormSubmitButton';
import { FormSuggestedIPInput } from './defguard-ui/components/form/FormSuggestedIPInput/FormSuggestedIPInput';
import { FormTextarea } from './defguard-ui/components/form/FormTextarea/FormTextarea';
import { FormToggle } from './defguard-ui/components/form/FormToggle/FormToggle';
import { fieldContext, formContext } from './form-context';

export { useFieldContext, useFormContext } from './form-context';

export const { useAppForm, withFieldGroup, withForm } = createFormHook({
  fieldContext,
  formContext,
  fieldComponents: {
    FormTextarea,
    FormInput,
    FormSelect,
    FormCheckbox,
    FormRadio,
    FormToggle,
    FormSuggestedIPInput,
    FormSelectMultiple,
    FormInteractiveBlock,
    FormUploadField,
    FormPemUploadField,
    FormCheckboxGroup,
    FormDateInput,
    FormChipInput,
    FormMultiSelect,
    FormSecretInput,
  },
  formComponents: {
    FormSubmitButton,
  },
});
